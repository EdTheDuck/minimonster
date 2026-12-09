//! Codex CLI: ~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl.
//! Format not yet checked against real files (Codex isn't installed on the dev machine).

use super::{UsageEvent, contains};
use serde::Deserialize;

#[derive(Deserialize)]
struct Line {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    timestamp: String,
    payload: Option<Payload>,
}

#[derive(Deserialize)]
struct Payload {
    #[serde(default, rename = "type")]
    kind: String,
    model: Option<String>,
    info: Option<Info>,
}

#[derive(Deserialize)]
struct Info {
    total_token_usage: Usage,
    last_token_usage: Usage,
}

#[derive(Deserialize)]
struct Usage {
    #[serde(default)]
    input_tokens: i64,
    #[serde(default)]
    cached_input_tokens: i64,
    #[serde(default)]
    output_tokens: i64,
    #[serde(default)]
    reasoning_output_tokens: i64,
    #[serde(default)]
    total_tokens: i64,
}

pub fn wants(line: &[u8]) -> bool {
    contains(line, b"token_count") || contains(line, b"turn_context")
}

/// `model` carries the model from the latest `turn_context` line between calls.
pub fn parse(line: &[u8], session: &str, model: &mut Option<String>) -> serde_json::Result<Option<UsageEvent>> {
    let l: Line = serde_json::from_slice(line)?;
    let Some(p) = l.payload else { return Ok(None) };
    if l.kind == "turn_context" {
        if p.model.is_some() {
            *model = p.model;
        }
        return Ok(None);
    }
    if l.kind != "event_msg" || p.kind != "token_count" {
        return Ok(None);
    }
    // Rate-limit-only updates carry `"info": null`.
    let Some(info) = p.info else { return Ok(None) };
    let u = info.last_token_usage;
    Ok(Some(UsageEvent {
        // The running total grows every turn, so it names the turn. Repeated
        // token_count events for the same turn map to the same key.
        dedupe_key: format!("cx:{session}:{}", info.total_token_usage.total_tokens),
        source: "codex",
        model: model.clone(),
        session_id: Some(session.to_string()),
        ts: l.timestamp,
        input: (u.input_tokens - u.cached_input_tokens).max(0),
        output: u.output_tokens,
        cache_read: u.cached_input_tokens,
        cache_write: 0,
        reasoning: u.reasoning_output_tokens,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_count_uses_model_from_turn_context() {
        let ctx = br#"{"timestamp":"2026-12-01T10:00:00.000Z","type":"turn_context","payload":{"cwd":"x","model":"gpt-5-codex"}}"#;
        let tc = br#"{"timestamp":"2026-12-01T10:00:05.000Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":5000,"cached_input_tokens":3000,"output_tokens":400,"reasoning_output_tokens":100,"total_tokens":5400},"last_token_usage":{"input_tokens":1200,"cached_input_tokens":1000,"output_tokens":150,"reasoning_output_tokens":50,"total_tokens":1350}}}}"#;
        let null_info = br#"{"timestamp":"2026-12-01T10:00:06.000Z","type":"event_msg","payload":{"type":"token_count","info":null}}"#;
        let mut model = None;
        assert!(wants(ctx) && wants(tc));
        assert_eq!(parse(ctx, "s1", &mut model).unwrap(), None);
        let e = parse(tc, "s1", &mut model).unwrap().unwrap();
        assert_eq!(e.dedupe_key, "cx:s1:5400");
        assert_eq!(e.model.as_deref(), Some("gpt-5-codex"));
        assert_eq!((e.input, e.output, e.cache_read, e.reasoning), (200, 150, 1000, 50));
        assert_eq!(parse(null_info, "s1", &mut model).unwrap(), None);
    }
}
