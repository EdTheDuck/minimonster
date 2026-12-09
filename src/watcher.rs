//! Background thread: polls the AI tools' log files and feeds the ledger.

use crate::db::{self, Stats};
use crate::parsers::{UsageEvent, claude, codex, gemini};
use rusqlite::Connection;
use std::collections::HashSet;
use std::error::Error;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use std::time::{Duration, Instant};

pub struct SourceInfo {
    pub label: &'static str,
    /// `usage_event.source` value.
    pub db_name: &'static str,
    /// Shown in place of a number when no logs exist.
    pub missing: &'static str,
}

pub const SOURCES: [SourceInfo; 3] = [
    SourceInfo { label: "Claude Code", db_name: "claude_code", missing: "not found" },
    SourceInfo { label: "Codex CLI", db_name: "codex", missing: "not found" },
    SourceInfo { label: "Gemini CLI", db_name: "gemini", missing: "no telemetry file (see README)" },
];

#[derive(Clone, Default)]
pub struct Report {
    pub stats: Stats,
    /// Lines up with SOURCES.
    pub found: [bool; 3],
    /// Percent done while a big backfill runs; stats are stale until it's None.
    pub progress: Option<u8>,
    pub parse_errors: u64,
    pub failed: bool,
}

pub struct Roots {
    pub claude: Vec<PathBuf>,
    pub codex: Vec<PathBuf>,
    pub gemini: PathBuf,
}

#[derive(Clone, Copy)]
enum Kind {
    Claude,
    Codex,
    Gemini,
}

/// `proxied` carries events from the local model proxy; they are written on each poll.
pub fn spawn(db_path: PathBuf, roots: Roots, poll: Duration, tx: Sender<Report>, proxied: Receiver<UsageEvent>) {
    std::thread::Builder::new()
        .name("watcher".into())
        .spawn(move || {
            if let Err(e) = run(&db_path, &roots, poll, &tx, &proxied) {
                crate::log(&format!("token watcher stopped: {e}"));
                let _ = tx.send(Report { failed: true, ..Default::default() });
            }
        })
        .expect("spawn watcher thread");
}

fn run(db_path: &Path, roots: &Roots, poll: Duration, tx: &Sender<Report>, proxied: &Receiver<UsageEvent>) -> rusqlite::Result<()> {
    let mut conn = db::open(db_path)?;
    let mut cursors = db::load_cursors(&conn)?;
    let mut parse_errors = 0;
    let mut warned = HashSet::new();
    let mut stats_at: Option<Instant> = None;

    loop {
        let mut files = Vec::new();
        for dir in &roots.claude {
            walk_jsonl(dir, Kind::Claude, &mut files);
        }
        for dir in &roots.codex {
            walk_jsonl(dir, Kind::Codex, &mut files);
        }
        if let Ok(m) = std::fs::metadata(&roots.gemini) {
            files.push((Kind::Gemini, roots.gemini.clone(), m.len()));
        }
        let found = [
            roots.claude.iter().any(|d| d.is_dir()),
            roots.codex.iter().any(|d| d.is_dir()),
            roots.gemini.is_file(),
        ];

        let pending: u64 = files.iter().map(|(_, p, len)| len - start_of(&cursors, p, *len)).sum();
        let show_progress = pending > 64 << 20;
        let (mut done, mut progress_at) = (0, Instant::now());
        let mut changed = false;

        let t = conn.transaction()?;
        for e in proxied.try_iter() {
            db::upsert(&t, &e)?;
            changed = true;
        }
        t.commit()?;

        for (kind, path, len) in files {
            let start = start_of(&cursors, &path, len);
            if start == len {
                continue;
            }
            let key = path.to_string_lossy().into_owned();
            let state = if start == 0 { None } else { cursors.get(&key).and_then(|c| c.1.clone()) };
            let t = conn.transaction()?;
            match ingest(&t, kind, &path, start, state, &mut parse_errors) {
                Ok((end, state)) => {
                    db::save_cursor(&t, &key, end, state.as_deref())?;
                    t.commit()?;
                    changed |= end != start;
                    cursors.insert(key, (end, state));
                }
                Err(e) => {
                    if warned.insert(key) {
                        crate::log(&format!("reading {}: {e}", path.display()));
                    }
                }
            }
            done += len - start;
            if show_progress && progress_at.elapsed() >= Duration::from_secs(1) {
                progress_at = Instant::now();
                let pct = (done * 100 / pending.max(1)).min(99) as u8;
                let _ = tx.send(Report { found, progress: Some(pct), parse_errors, ..Default::default() });
            }
        }

        // Also refresh once a minute so "today" rolls over at midnight.
        if changed || stats_at.is_none_or(|t| t.elapsed() >= Duration::from_secs(60)) {
            stats_at = Some(Instant::now());
            let report = Report { stats: db::stats(&conn)?, found, progress: None, parse_errors, failed: false };
            if tx.send(report).is_err() {
                return Ok(()); // app is shutting down
            }
        }
        std::thread::sleep(poll);
    }
}

type Cursors = std::collections::HashMap<String, (u64, Option<String>)>;

fn start_of(cursors: &Cursors, path: &Path, len: u64) -> u64 {
    let offset = cursors.get(&*path.to_string_lossy()).map_or(0, |c| c.0);
    if len < offset { 0 } else { offset } // shrank: truncated or replaced
}

/// Parses `path` from byte `start` and upserts its events. Returns the offset just past
/// the last complete record, plus parser state to resume with.
fn ingest(
    db: &Connection,
    kind: Kind,
    path: &Path,
    start: u64,
    state: Option<String>,
    errors: &mut u64,
) -> Result<(u64, Option<String>), Box<dyn Error>> {
    match kind {
        Kind::Claude => {
            let end = read_lines(path, start, |line| {
                if claude::wants(line) {
                    match claude::parse(line) {
                        Ok(Some(e)) => db::upsert(db, &e)?,
                        Ok(None) => {}
                        Err(_) => *errors += 1,
                    }
                }
                Ok(())
            })?;
            Ok((end, None))
        }
        Kind::Codex => {
            let session = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let mut model = state;
            let end = read_lines(path, start, |line| {
                if codex::wants(line) {
                    match codex::parse(line, &session, &mut model) {
                        Ok(Some(e)) => db::upsert(db, &e)?,
                        Ok(None) => {}
                        Err(_) => *errors += 1,
                    }
                }
                Ok(())
            })?;
            Ok((end, model))
        }
        Kind::Gemini => {
            // ponytail: reads all new bytes at once; the telemetry file grows slowly.
            let mut f = File::open(path)?;
            f.seek(SeekFrom::Start(start))?;
            let mut buf = Vec::new();
            f.read_to_end(&mut buf)?;
            let (events, used) = gemini::parse(&buf, errors);
            for e in &events {
                db::upsert(db, e)?;
            }
            Ok((start + used as u64, None))
        }
    }
}

/// Streams complete lines from `start` in 4 MB chunks (some logs pass 400 MB).
/// A trailing line without its newline is left for the next poll.
fn read_lines(
    path: &Path,
    start: u64,
    mut on_line: impl FnMut(&[u8]) -> rusqlite::Result<()>,
) -> Result<u64, Box<dyn Error>> {
    let mut f = File::open(path)?;
    f.seek(SeekFrom::Start(start))?;
    let mut offset = start;
    let mut buf = Vec::new();
    let mut chunk = vec![0u8; 4 << 20];
    loop {
        let n = f.read(&mut chunk)?;
        if n == 0 {
            return Ok(offset);
        }
        buf.extend_from_slice(&chunk[..n]);
        let Some(last) = memchr::memrchr(b'\n', &buf) else { continue };
        let mut line_start = 0;
        for nl in memchr::memchr_iter(b'\n', &buf[..=last]) {
            on_line(&buf[line_start..nl])?;
            line_start = nl + 1;
        }
        offset += (last + 1) as u64;
        buf.drain(..=last);
    }
}

fn walk_jsonl(dir: &Path, kind: Kind, out: &mut Vec<(Kind, PathBuf, u64)>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let path = e.path();
        if ft.is_dir() {
            walk_jsonl(&path, kind, out);
        } else if path.extension().is_some_and(|x| x == "jsonl") {
            // Cheap on Windows: size comes from the directory listing itself.
            if let Ok(m) = e.metadata() {
                out.push((kind, path, m.len()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn read_lines_leaves_partial_line_for_later() {
        let dir = std::env::temp_dir().join(format!("minimonster-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.jsonl");
        let mut f = File::create(&path).unwrap();
        f.write_all(b"one\ntwo\nthr").unwrap();
        let mut seen = Vec::new();
        let end = read_lines(&path, 0, |l| Ok(seen.push(l.to_vec()))).unwrap();
        assert_eq!((seen.len(), end), (2, 8));
        f.write_all(b"ee\n").unwrap();
        let mut seen = Vec::new();
        let end = read_lines(&path, end, |l| Ok(seen.push(l.to_vec()))).unwrap();
        assert_eq!((seen, end), (vec![b"three".to_vec()], 14));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
