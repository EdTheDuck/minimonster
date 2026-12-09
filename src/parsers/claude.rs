//! Claude Code: ~/.claude/projects/**/*.jsonl, one JSON object per line.

use super::{UsageEvent, contains};
use serde::Deserialize;

#[derive(Deserialize)]
struct Line {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    timestamp: String,
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
    #[serde(rename = "requestId")]
    request_id: Option<String>,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    id: Option<String>,
    model: Option<String>,
    usage: Option<Usage>,
}

#[derive(Deserialize)]
struct Usage {
    input_tokens: Option<i64>,
    output_tokens: Option<i64>,
    cache_creation_input_tokens: Option<i64>,
    cache_read_input_tokens: Option<i64>,
    output_tokens_details: Option<Details>,
}

#[derive(Deserialize)]
struct Details {
    thinking_tokens: Option<i64>,
}

/// Cheap byte check before parsing. Claude Code writes compact JSON, and quoted
/// text inside other lines is escaped (`\"type\":\"assistant\"`), so it never matches.
pub fn wants(line: &[u8]) -> bool {
    contains(line, br#""type":"assistant""#) && contains(line, br#""usage""#)
}

pub fn parse(line: &[u8]) -> serde_json::Result<Option<UsageEvent>> {
    let l: Line = serde_json::from_slice(line)?;
    let Some(m) = l.message else { return Ok(None) };
    let (Some(id), Some(u)) = (m.id, m.usage) else { return Ok(None) };
    if l.kind != "assistant" {
        return Ok(None);
    }
    // One response is written as several lines (one per content block) with the
    // same ids. The database keeps the largest counts per key.
    let e = UsageEvent {
        dedupe_key: format!("cc:{id}:{}", l.request_id.as_deref().unwrap_or("")),
        source: "claude_code",
        model: m.model,
        session_id: l.session_id,
        ts: l.timestamp,
        input: u.input_tokens.unwrap_or(0),
        output: u.output_tokens.unwrap_or(0),
        cache_read: u.cache_read_input_tokens.unwrap_or(0),
        cache_write: u.cache_creation_input_tokens.unwrap_or(0),
        reasoning: u.output_tokens_details.and_then(|d| d.thinking_tokens).unwrap_or(0),
    };
    // Synthetic messages (API errors) carry all-zero usage.
    Ok((e.input + e.output + e.cache_read + e.cache_write > 0).then_some(e))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Real line from Claude Code 2.1.340, content and ids scrubbed.
    const LINE: &str = r#"{"parentUuid":"00000000-0000-0000-0000-000000000003","isSidechain":false,"type":"assistant","timestamp":"2026-12-09T09:42:56.773Z","requestId":"req_01TestRequestId000000000","version":"2.1.340","uuid":"00000000-0000-0000-0000-000000000002","sessionId":"00000000-0000-0000-0000-000000000001","cwd":"C:\\\\scrubbed","message":{"id":"msg_01TestMessageId000000000","type":"message","role":"assistant","model":"claude-fable-5-2","content":[{"type":"text","text":"scrubbed"}],"stop_reason":"tool_use","usage":{"input_tokens":2,"cache_creation_input_tokens":30102,"cache_read_input_tokens":26180,"output_tokens":298,"output_tokens_details":{"thinking_tokens":194},"server_tool_use":{"web_search_requests":0,"web_fetch_requests":0},"service_tier":"standard","cache_creation":{"ephemeral_1h_input_tokens":30102,"ephemeral_5m_input_tokens":0},"inference_geo":"global","iterations":[{"input_tokens":2,"output_tokens":298,"cache_read_input_tokens":26180,"cache_creation_input_tokens":30102,"cache_creation":{"ephemeral_5m_input_tokens":0,"ephemeral_1h_input_tokens":30102},"type":"message"}],"speed":"standard","fallback_credit":null}}}"#;

    #[test]
    fn parses_real_assistant_line() {
        assert!(wants(LINE.as_bytes()));
        let e = parse(LINE.as_bytes()).unwrap().unwrap();
        assert_eq!(e.dedupe_key, "cc:msg_01TestMessageId000000000:req_01TestRequestId000000000");
        assert_eq!(e.model.as_deref(), Some("claude-fable-5-2"));
        assert_eq!((e.input, e.output, e.cache_read, e.cache_write, e.reasoning), (2, 298, 26180, 30102, 194));
        assert_eq!(e.ts, "2026-12-09T09:42:56.773Z");
    }

    #[test]
    fn skips_quoted_assistant_text_and_zero_usage() {
        let user = r#"{"type":"user","message":{"role":"user","content":"look: {\"type\":\"assistant\",\"usage\":{}}"}}"#;
        assert!(!wants(user.as_bytes()));
        let zero = LINE.replace(r#""input_tokens":2,"#, r#""input_tokens":0,"#)
            .replace(r#""cache_creation_input_tokens":30102,"cache_read_input_tokens":26180,"output_tokens":298,"#,
                     r#""cache_creation_input_tokens":0,"cache_read_input_tokens":0,"output_tokens":0,"#);
        assert_eq!(parse(zero.as_bytes()).unwrap(), None);
    }
}
