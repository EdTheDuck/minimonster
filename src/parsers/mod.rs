//! One parser per AI tool. Each turns raw log bytes into usage events and nothing else:
//! structs declare only count fields, so prompt and response text is never kept.

pub mod claude;
pub mod codex;
pub mod gemini;
pub mod local;

/// Counts are normalized across providers: `input` is uncached input only,
/// `output` includes reasoning, and `reasoning` repeats that part for display.
#[derive(Debug, Default, PartialEq)]
pub struct UsageEvent {
    pub dedupe_key: String,
    pub source: &'static str,
    pub model: Option<String>,
    pub session_id: Option<String>,
    /// ISO-8601 UTC as the tool wrote it. The database normalizes the format.
    pub ts: String,
    pub input: i64,
    pub output: i64,
    pub cache_read: i64,
    pub cache_write: i64,
    pub reasoning: i64,
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    memchr::memmem::find(haystack, needle).is_some()
}
