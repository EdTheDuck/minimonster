//! Gemini CLI telemetry outfile: concatenated, possibly pretty-printed JSON objects.
//! Format not yet checked against real files (Gemini CLI isn't installed on the dev machine).

use super::UsageEvent;
use serde_json::Value;

/// Parses complete objects from `buf`. Returns the events and how many bytes were
/// consumed; an object cut off at the end waits for the next read.
pub fn parse(buf: &[u8], errors: &mut u64) -> (Vec<UsageEvent>, usize) {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < buf.len() {
        let mut it = serde_json::Deserializer::from_slice(&buf[pos..]).into_iter::<Value>();
        match it.next() {
            None => {
                pos = buf.len(); // only whitespace left
            }
            Some(Ok(v)) => {
                pos += it.byte_offset();
                out.extend(event(&v));
            }
            Some(Err(e)) if e.is_eof() => break,
            Some(Err(_)) => {
                *errors += 1;
                // Skip to the next object that starts a line.
                match memchr::memmem::find(&buf[pos + 1..], b"\n{") {
                    Some(i) => pos += i + 2,
                    None => break,
                }
            }
        }
    }
    (out, pos)
}

fn event(v: &Value) -> Option<UsageEvent> {
    let a = v.get("attributes")?;
    if a.get("event.name")?.as_str()? != "gemini_cli.api_response" {
        return None;
    }
    let n = |k: &str| a.get(k).and_then(Value::as_i64).unwrap_or(0);
    let s = |k: &str| a.get(k).and_then(Value::as_str);
    let ts = s("event.timestamp")?.to_string();
    let cached = n("cached_content_token_count");
    let thoughts = n("thoughts_token_count");
    Some(UsageEvent {
        // One prompt can make several API calls; the timestamp tells them apart.
        dedupe_key: format!("gm:{}:{}:{ts}", s("session.id").unwrap_or(""), s("prompt_id").unwrap_or("")),
        source: "gemini",
        model: s("model").map(str::to_string),
        session_id: s("session.id").map(str::to_string),
        ts,
        input: (n("input_token_count") - cached).max(0) + n("tool_token_count"),
        output: n("output_token_count") + thoughts,
        cache_read: cached,
        cache_write: 0,
        reasoning: thoughts,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RECORD: &str = r#"{
  "body": "API response from gemini-2.5-pro.",
  "attributes": {
    "session.id": "s1",
    "event.name": "gemini_cli.api_response",
    "event.timestamp": "2026-12-01T10:00:00.000Z",
    "model": "gemini-2.5-pro",
    "prompt_id": "p1",
    "input_token_count": 1000,
    "output_token_count": 200,
    "cached_content_token_count": 600,
    "thoughts_token_count": 50,
    "tool_token_count": 10
  }
}
"#;

    #[test]
    fn parses_pretty_printed_records_and_waits_for_partial_ones() {
        let other = r#"{"attributes":{"event.name":"gemini_cli.user_prompt"}}"#;
        let buf = format!("{RECORD}{other}\n{}", &RECORD[..40]);
        let mut errors = 0;
        let (events, used) = parse(buf.as_bytes(), &mut errors);
        assert_eq!(errors, 0);
        assert_eq!(events.len(), 1);
        let e = &events[0];
        assert_eq!(e.dedupe_key, "gm:s1:p1:2026-12-01T10:00:00.000Z");
        assert_eq!((e.input, e.output, e.cache_read, e.reasoning), (410, 250, 600, 50));
        assert_eq!(used, RECORD.len() + other.len(), "partial record must not be consumed");
    }

    #[test]
    fn skips_garbage() {
        let buf = format!("not json\n{RECORD}");
        let mut errors = 0;
        let (events, used) = parse(buf.as_bytes(), &mut errors);
        assert_eq!((events.len(), errors), (1, 1));
        assert_eq!(used, buf.len());
    }
}
