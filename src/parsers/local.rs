//! Token counts in Ollama and LM Studio responses, as seen by the proxy.

use super::UsageEvent;
use serde_json::Value;

/// Endpoints that spend tokens. Other calls (model lists, pulls) aren't expected to carry counts.
pub fn is_inference(path: &str) -> bool {
    ["/generate", "/chat", "/embed", "/embeddings", "/completions", "/responses"]
        .iter()
        .any(|s| path.ends_with(s))
}

/// Counts from a whole response body: one JSON object, an NDJSON stream, or an SSE stream.
/// `truncated` means the front of the body was dropped. Source and key are left for the caller.
pub fn usage(body: &[u8], truncated: bool) -> Option<UsageEvent> {
    if !truncated {
        if let Ok(v) = serde_json::from_slice::<Value>(body) {
            return from_value(&v);
        }
    }
    // Streams carry the counts in one of the last records.
    body.split(|&b| b == b'\n').rev().find_map(|line| {
        let line = line.trim_ascii();
        let json = line.strip_prefix(b"data:").unwrap_or(line).trim_ascii();
        serde_json::from_slice::<Value>(json).ok().and_then(|v| from_value(&v))
    })
}

fn from_value(v: &Value) -> Option<UsageEvent> {
    let n = |v: &Value, k: &str| v.get(k).and_then(Value::as_i64);
    // OpenAI Responses API streams wrap the final object: {"type":"response.completed","response":{...}}
    if let Some(inner) = v.get("response").filter(|r| r.is_object()) {
        return from_value(inner);
    }
    let model = v.get("model").and_then(Value::as_str).map(str::to_string);

    // Ollama native: last record of /api/generate and /api/chat, and /api/embed.
    if n(v, "prompt_eval_count").is_some() || n(v, "eval_count").is_some() {
        return Some(UsageEvent {
            model,
            input: n(v, "prompt_eval_count").unwrap_or(0),
            output: n(v, "eval_count").unwrap_or(0),
            ..Default::default()
        });
    }

    // OpenAI-compatible endpoints on both servers, and LM Studio's /api/v0.
    let u = v.get("usage").filter(|u| u.is_object())?;
    let input = n(u, "prompt_tokens").or(n(u, "input_tokens"))?;
    let cached = u.get("prompt_tokens_details").and_then(|d| n(d, "cached_tokens")).unwrap_or(0);
    Some(UsageEvent {
        model,
        input: (input - cached).max(0),
        output: n(u, "completion_tokens").or(n(u, "output_tokens")).unwrap_or(0),
        cache_read: cached,
        reasoning: u.get("completion_tokens_details").and_then(|d| n(d, "reasoning_tokens")).unwrap_or(0),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts(body: &str) -> Option<(Option<String>, i64, i64, i64, i64)> {
        usage(body.as_bytes(), false).map(|e| (e.model, e.input, e.output, e.cache_read, e.reasoning))
    }

    #[test]
    fn ollama_native_stream_and_single() {
        let stream = "{\"model\":\"llama3\",\"message\":{\"content\":\"Hi\"},\"done\":false}\n\
                      {\"model\":\"llama3\",\"done\":true,\"prompt_eval_count\":12,\"eval_count\":34}\n";
        assert_eq!(counts(stream), Some((Some("llama3".into()), 12, 34, 0, 0)));
        let single = r#"{"model":"llama3","response":"Hi there","done":true,"context":[1,2,3],"prompt_eval_count":5,"eval_count":7}"#;
        assert_eq!(counts(single), Some((Some("llama3".into()), 5, 7, 0, 0)));
    }

    #[test]
    fn openai_compatible_json_and_sse() {
        let json = r#"{"id":"c1","model":"qwen3","choices":[],"usage":{"prompt_tokens":100,"completion_tokens":20,"prompt_tokens_details":{"cached_tokens":40},"completion_tokens_details":{"reasoning_tokens":5}}}"#;
        assert_eq!(counts(json), Some((Some("qwen3".into()), 60, 20, 40, 5)));
        let sse = "data: {\"model\":\"qwen3\",\"choices\":[{\"delta\":{\"content\":\"Hi\"}}]}\n\n\
                   data: {\"model\":\"qwen3\",\"choices\":[],\"usage\":{\"prompt_tokens\":9,\"completion_tokens\":3}}\n\n\
                   data: [DONE]\n\n";
        assert_eq!(counts(sse), Some((Some("qwen3".into()), 9, 3, 0, 0)));
        let responses = "event: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"model\":\"qwen3\",\"usage\":{\"input_tokens\":8,\"output_tokens\":2}}}\n\n";
        assert_eq!(counts(responses), Some((Some("qwen3".into()), 8, 2, 0, 0)));
    }

    #[test]
    fn stream_without_usage_has_no_counts() {
        let sse = "data: {\"model\":\"qwen3\",\"choices\":[{\"delta\":{\"content\":\"Hi\"}}],\"usage\":null}\n\ndata: [DONE]\n\n";
        assert_eq!(counts(sse), None);
        assert!(is_inference("/v1/chat/completions") && is_inference("/api/chat") && !is_inference("/api/tags"));
    }
}
