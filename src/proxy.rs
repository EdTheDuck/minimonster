//! Opt-in localhost proxy for Ollama and LM Studio, which keep no token log on disk.
//! Requests and responses pass through unchanged (Host and Origin included, so the
//! upstream server's own checks still apply). A copy of each response is scanned for counts.

use crate::parsers::{UsageEvent, local};
use http_body_util::{Either, Full};
use hyper::body::{Body, Bytes, Frame, Incoming, SizeHint};
use hyper::header::HeaderMap;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use std::convert::Infallible;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::task::{Context, Poll};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::watch;

/// Inference responses that carried no counts, e.g. streams sent without `include_usage`.
pub static UNCOUNTED: AtomicU64 = AtomicU64::new(0);
static SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy)]
pub struct Route {
    /// `usage_event.source` value.
    pub source: &'static str,
    pub listen: u16,
    pub upstream: u16,
}

/// Running proxy. Dropping it closes the listeners and stops the thread.
pub struct Proxy {
    stop: watch::Sender<bool>,
    thread: Option<std::thread::JoinHandle<()>>,
    pub ports: Vec<u16>,
}

impl Drop for Proxy {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Binds every route on 127.0.0.1 (never 0.0.0.0) before returning, so a taken
/// port fails here, on the caller's thread, with the port in the message.
pub fn start(routes: &[Route], events: Sender<UsageEvent>) -> std::io::Result<Proxy> {
    let mut bound = Vec::new();
    for r in routes {
        let l = std::net::TcpListener::bind(("127.0.0.1", r.listen)).map_err(|e| {
            let why = if e.kind() == std::io::ErrorKind::AddrInUse { "in use".to_string() } else { e.to_string() };
            std::io::Error::new(e.kind(), format!("port {} {why}", r.listen))
        })?;
        l.set_nonblocking(true)?;
        bound.push((l, *r));
    }
    let ports = bound.iter().map(|(l, _)| l.local_addr().map(|a| a.port())).collect::<Result<_, _>>()?;
    let run_id = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let (stop, stop_rx) = watch::channel(false);
    let thread = std::thread::Builder::new().name("proxy".into()).spawn(move || {
        let rt = match tokio::runtime::Builder::new_current_thread().enable_io().build() {
            Ok(rt) => rt,
            Err(e) => return crate::log(&format!("proxy runtime: {e}")),
        };
        rt.block_on(async move {
            let mut tasks = Vec::new();
            for (l, route) in bound {
                match tokio::net::TcpListener::from_std(l) {
                    Ok(l) => tasks.push(tokio::spawn(serve(l, route, events.clone(), stop_rx.clone(), run_id))),
                    Err(e) => crate::log(&format!("proxy listener: {e}")),
                }
            }
            for t in tasks {
                let _ = t.await;
            }
        });
        // Dropping the runtime here cancels connections still open.
    })?;
    Ok(Proxy { stop, thread: Some(thread), ports })
}

async fn serve(
    listener: tokio::net::TcpListener,
    route: Route,
    events: Sender<UsageEvent>,
    mut stop: watch::Receiver<bool>,
    run_id: u128,
) {
    loop {
        tokio::select! {
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else { continue };
                let events = events.clone();
                tokio::spawn(async move {
                    let svc = hyper::service::service_fn(move |req| forward(req, route, events.clone(), run_id));
                    let _ = hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), svc).await;
                });
            }
            _ = stop.changed() => return,
        }
    }
}

type Reply = Response<Either<Tee, Full<Bytes>>>;

async fn forward(mut req: Request<Incoming>, route: Route, events: Sender<UsageEvent>, run_id: u128) -> Result<Reply, Infallible> {
    strip_hop_headers(req.headers_mut());
    let expect = req.method() == hyper::Method::POST && local::is_inference(req.uri().path());
    let upstream = match tokio::net::TcpStream::connect(("127.0.0.1", route.upstream)).await {
        Ok(s) => s,
        Err(_) => return Ok(bad_gateway(format!("nothing is listening on 127.0.0.1:{}", route.upstream))),
    };
    // ponytail: one upstream connection per request; loopback connects are cheap.
    let (mut sender, conn) = match hyper::client::conn::http1::handshake(TokioIo::new(upstream)).await {
        Ok(x) => x,
        Err(e) => return Ok(bad_gateway(e.to_string())),
    };
    tokio::spawn(conn);
    let mut resp = match sender.send_request(req).await {
        Ok(r) => r,
        Err(e) => return Ok(bad_gateway(e.to_string())),
    };
    strip_hop_headers(resp.headers_mut());
    let scan = Scan { expect: expect && resp.status().is_success(), buf: Vec::new(), truncated: false, route, events, run_id };
    Ok(resp.map(|inner| Either::Left(Tee { inner, scan })))
}

fn bad_gateway(why: String) -> Reply {
    let mut r = Response::new(Either::Right(Full::new(Bytes::from(format!("MiniMonster proxy: {why}\n")))));
    *r.status_mut() = StatusCode::BAD_GATEWAY;
    r
}

/// Per-connection headers describe our hop, not the upstream's.
fn strip_hop_headers(h: &mut HeaderMap) {
    for name in ["connection", "keep-alive", "proxy-connection", "transfer-encoding", "te", "trailer", "upgrade"] {
        h.remove(name);
    }
}

/// Response body passed through frame by frame, with a copy kept for counting.
struct Tee {
    inner: Incoming,
    scan: Scan,
}

impl Body for Tee {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        let poll = Pin::new(&mut self.inner).poll_frame(cx);
        if let Poll::Ready(Some(Ok(frame))) = &poll {
            if let Some(data) = frame.data_ref() {
                self.scan.push(data);
            }
        }
        poll
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

struct Scan {
    expect: bool,
    buf: Vec<u8>,
    truncated: bool,
    route: Route,
    events: Sender<UsageEvent>,
    run_id: u128,
}

impl Scan {
    fn push(&mut self, data: &[u8]) {
        if !self.expect {
            return;
        }
        self.buf.extend_from_slice(data);
        // ponytail: counts sit at the end of a response, so past 4 MB only the last 1 MB is kept.
        if self.buf.len() > 4 << 20 {
            self.buf.drain(..self.buf.len() - (1 << 20));
            self.truncated = true;
        }
    }
}

/// Runs when the response is done, or cut off by the client.
impl Drop for Scan {
    fn drop(&mut self) {
        if !self.expect {
            return;
        }
        match local::usage(&self.buf, self.truncated) {
            Some(mut e) => {
                e.source = self.route.source;
                e.dedupe_key = format!("px:{}:{}:{}", self.route.source, self.run_id, SEQ.fetch_add(1, Ordering::Relaxed));
                // e.ts stays empty: the database stamps the current time.
                let _ = self.events.send(e);
            }
            None => {
                UNCOUNTED.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::time::Duration;

    /// A streamed reply must reach the client chunk by chunk (no buffering), and its
    /// final record must turn into a usage event.
    #[test]
    fn streams_through_and_records_usage() {
        let upstream = TcpListener::bind("127.0.0.1:0").unwrap();
        let upstream_port = upstream.local_addr().unwrap().port();
        let (client_saw_first, wait_for_client) = std::sync::mpsc::channel::<()>();
        let server = std::thread::spawn(move || {
            let (mut s, _) = upstream.accept().unwrap();
            let mut req = Vec::new();
            let mut byte = [0u8; 1];
            while !req.ends_with(b"\r\n\r\n") {
                s.read_exact(&mut byte).unwrap();
                req.push(byte[0]);
            }
            let mut body = [0u8; 2];
            s.read_exact(&mut body).unwrap();
            let chunk = |s: &mut TcpStream, data: &str| write!(s, "{:x}\r\n{data}\r\n", data.len()).unwrap();
            write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nTransfer-Encoding: chunked\r\n\r\n").unwrap();
            chunk(&mut s, "{\"model\":\"llama3\",\"message\":{\"content\":\"Hi\"},\"done\":false}\n");
            s.flush().unwrap();
            wait_for_client.recv_timeout(Duration::from_secs(5)).expect("first chunk never reached the client");
            chunk(&mut s, "{\"model\":\"llama3\",\"done\":true,\"prompt_eval_count\":12,\"eval_count\":34}\n");
            write!(s, "0\r\n\r\n").unwrap();
            String::from_utf8(req).unwrap()
        });

        let (tx, events) = std::sync::mpsc::channel();
        let proxy = start(&[Route { source: "ollama", listen: 0, upstream: upstream_port }], tx).unwrap();
        let mut c = TcpStream::connect(("127.0.0.1", proxy.ports[0])).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        write!(c, "POST /api/chat HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\n\r\n{{}}").unwrap();

        let mut got = Vec::new();
        let mut buf = [0u8; 4096];
        let mut signalled = false;
        while !got.ends_with(b"0\r\n\r\n") {
            let n = c.read(&mut buf).expect("reading from proxy");
            assert!(n > 0, "proxy closed early: {}", String::from_utf8_lossy(&got));
            got.extend_from_slice(&buf[..n]);
            if !signalled && got.windows(2).any(|w| w == b"Hi") {
                signalled = true;
                client_saw_first.send(()).unwrap();
            }
        }
        let req = server.join().unwrap();
        assert!(req.starts_with("POST /api/chat"), "request forwarded as is: {req}");
        assert!(String::from_utf8_lossy(&got).contains("eval_count"));

        let e = events.recv_timeout(Duration::from_secs(5)).expect("usage event");
        assert_eq!((e.source, e.model.as_deref(), e.input, e.output), ("ollama", Some("llama3"), 12, 34));
        assert!(e.dedupe_key.starts_with("px:ollama:"));
        drop(proxy);
    }

    #[test]
    fn upstream_down_gives_502_and_taken_port_names_itself() {
        let free = TcpListener::bind("127.0.0.1:0").unwrap();
        let dead_port = free.local_addr().unwrap().port();
        drop(free);
        let (tx, _events) = std::sync::mpsc::channel();
        let proxy = start(&[Route { source: "lmstudio", listen: 0, upstream: dead_port }], tx.clone()).unwrap();
        let mut c = TcpStream::connect(("127.0.0.1", proxy.ports[0])).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        write!(c, "GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n").unwrap();
        let mut resp = String::new();
        let _ = c.read_to_string(&mut resp);
        assert!(resp.starts_with("HTTP/1.1 502"), "{resp}");

        let err = start(&[Route { source: "lmstudio", listen: proxy.ports[0], upstream: dead_port }], tx).err().unwrap();
        assert_eq!(err.to_string(), format!("port {} in use", proxy.ports[0]));
    }
}
