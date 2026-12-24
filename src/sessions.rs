//! Reads omp session transcripts (JSONL). Read-only. Only `message` and
//! `custom_message` records are kept; other record types are skipped.

use std::collections::BTreeMap;
use std::rc::Rc;
use std::io;
use std::path::Path;
use std::time::SystemTime;

use chrono::{DateTime, FixedOffset};
use serde::Deserialize;
use serde_json::Value;

use crate::tail::Tailer;

/// One conversation entry.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    /// None when the timestamp is missing or unparsable.
    pub time: Option<DateTime<FixedOffset>>,
    /// Message role, or the customType for custom_message records.
    pub role: String,
    pub text: String,
}

/// Newest user, assistant or toolResult message of a transcript. Covers
/// messages with no text, such as a tool-only assistant turn.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Turn {
    /// user, assistant or toolResult; empty when none seen.
    pub role: String,
    /// The message calls one or more tools.
    pub tool_calls: bool,
}

/// One transcript file, as read up to the last poll.
#[derive(Debug, Clone, Default)]
pub struct Session {
    pub path: String,
    /// Session ID from the header record.
    pub id: String,
    /// Worktree the session ran in, from the header record.
    pub cwd: String,
    /// Latest title record; empty if none.
    pub title: String,
    /// Model of the newest assistant message; empty if none seen.
    pub model: String,
    /// Summed `usage.totalTokens` per model over this transcript.
    pub model_tokens: BTreeMap<String, u64>,
    /// Assistant message count per model over this transcript.
    pub model_msgs: BTreeMap<String, u64>,
    pub started: Option<DateTime<FixedOffset>>,
    /// Transcript mtime at the last read.
    pub modified: Option<SystemTime>,
    pub last: Turn,
    /// Shared, not copied: the feed appends in place while the TUI only reads.
    pub records: Rc<Vec<Record>>,
}

#[derive(Deserialize)]
struct Wire {
    #[serde(rename = "type", default)]
    kind: String,
    title: Option<String>,
    id: Option<String>,
    timestamp: Option<String>,
    cwd: Option<String>,
    #[serde(rename = "customType")]
    custom_type: Option<String>,
    content: Option<Value>,
    message: Option<WireMessage>,
}

#[derive(Deserialize)]
struct WireUsage {
    #[serde(rename = "totalTokens")]
    total_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct WireMessage {
    role: Option<String>,
    content: Option<Value>,
    model: Option<String>,
    usage: Option<WireUsage>,
}

/// Reads records appended to one transcript since the previous call. The header
/// fields are updated by every call; `last` and `title` start over when the
/// transcript is truncated or replaced.
pub struct Reader {
    pub id: String,
    pub cwd: String,
    pub title: String,
    pub model: String,
    pub model_tokens: BTreeMap<String, u64>,
    pub model_msgs: BTreeMap<String, u64>,
    pub started: Option<DateTime<FixedOffset>>,
    pub modified: Option<SystemTime>,
    pub last: Turn,
    t: Tailer,
}

impl Reader {
    pub fn new(path: impl Into<std::path::PathBuf>) -> Self {
        Reader {
            id: String::new(),
            cwd: String::new(),
            title: String::new(),
            model: String::new(),
            model_tokens: BTreeMap::new(),
            model_msgs: BTreeMap::new(),
            started: None,
            modified: None,
            last: Turn::default(),
            t: Tailer::new(path),
        }
    }

    /// Whether the transcript was truncated or replaced since the previous call.
    pub fn restarted(&self) -> bool {
        self.t.restarted()
    }

    /// Conversation records appended since the previous call.
    pub fn read_new(&mut self) -> io::Result<Vec<Record>> {
        let lines = self.t.read_new()?;
        if self.t.restarted() {
            self.last = Turn::default();
            self.title.clear();
            self.model.clear();
            self.model_tokens.clear();
            self.model_msgs.clear();
        }
        self.modified = self.t.mod_time();
        let mut recs = Vec::new();
        for line in &lines {
            // A line that does not match the wire shape is skipped, as in the Go reader.
            let Ok(w) = serde_json::from_slice::<Wire>(line) else {
                continue;
            };
            let ts = w
                .timestamp
                .as_deref()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok());
            match w.kind.as_str() {
                "session" => {
                    self.id = w.id.unwrap_or_default();
                    self.cwd = w.cwd.unwrap_or_default();
                    self.started = ts;
                }
                "title" => self.title = w.title.unwrap_or_default(),
                "message" => {
                    let Some(m) = w.message else { continue };
                    let role = m.role.unwrap_or_default();
                    if role == "assistant" {
                        if let Some(model) = &m.model {
                            if !model.is_empty() {
                                self.model = model.clone();
                                *self.model_msgs.entry(model.clone()).or_default() += 1;
                                if let Some(tokens) = m.usage.as_ref().and_then(|u| u.total_tokens) {
                                    if tokens > 0 {
                                        *self.model_tokens.entry(model.clone()).or_default() += tokens;
                                    }
                                }
                            }
                        }
                    }
                    let (text, tools) = message_body(m.content.as_ref());
                    if matches!(role.as_str(), "user" | "assistant" | "toolResult") {
                        self.last = Turn { role: role.clone(), tool_calls: tools };
                    }
                    append_record(&mut recs, ts, role, text);
                }
                "custom_message" => {
                    if let Some(Value::String(s)) = w.content {
                        append_record(&mut recs, ts, w.custom_type.unwrap_or_default(), s);
                    }
                }
                _ => {}
            }
        }
        Ok(recs)
    }
}

fn append_record(
    recs: &mut Vec<Record>,
    time: Option<DateTime<FixedOffset>>,
    role: String,
    text: String,
) {
    if text.trim().is_empty() {
        return;
    }
    recs.push(Record { time, role, text });
}

/// A message's text and whether it calls tools. Content is either a plain
/// string, or an array whose text parts are joined by newlines. Thinking parts
/// are dropped.
fn message_body(raw: Option<&Value>) -> (String, bool) {
    match raw {
        None | Some(Value::Null) => (String::new(), false),
        Some(Value::String(s)) => (s.clone(), false),
        Some(Value::Array(parts)) => {
            let mut text = String::new();
            let mut tools = false;
            for p in parts {
                match p.get("type").and_then(Value::as_str) {
                    Some("toolCall") => tools = true,
                    Some("text") => {
                        if !text.is_empty() {
                            text.push('\n');
                        }
                        text.push_str(p.get("text").and_then(Value::as_str).unwrap_or(""));
                    }
                    _ => {}
                }
            }
            (text, tools)
        }
        Some(_) => (String::new(), false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn reader_tracks_the_latest_assistant_model() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.jsonl");
        let mut f = std::fs::File::create(&path).unwrap();
        writeln!(f, r#"{{"type":"session","id":"s1","cwd":"/app/x","timestamp":"2026-12-24T00:00:00Z"}}"#).unwrap();
        writeln!(f, r#"{{"type":"message","message":{{"role":"user","content":"hi","timestamp":"2026-12-24T00:01:00Z"}}}}"#).unwrap();
        writeln!(f, r#"{{"type":"message","message":{{"role":"assistant","model":"claude-haiku-5-5","provider":"opencode-go","content":[{{"type":"text","text":"hello"}}],"timestamp":"2026-12-24T00:02:00Z"}}}}"#).unwrap();
        writeln!(f, r#"{{"type":"message","message":{{"role":"assistant","model":"claude-haiku-5-5","provider":"opencode-go","content":[{{"type":"text","text":"again"}}],"usage":{{"input":10,"output":32,"totalTokens":42}},"timestamp":"2026-12-24T00:03:00Z"}}}}"#).unwrap();
        drop(f);
        let s = load(&path).unwrap();
        assert_eq!(s.model, "claude-haiku-5-5");
        assert_eq!(s.model_tokens["claude-haiku-5-5"], 42);
        assert_eq!(s.model_msgs["claude-haiku-5-5"], 2);
        assert_eq!(s.id, "s1");
    }
}

/// Reads a transcript file in full.
pub fn load(path: &Path) -> io::Result<Session> {
    let mut r = Reader::new(path);
    let recs = r.read_new()?;
    Ok(Session {
        path: path.to_string_lossy().into_owned(),
        id: r.id,
        cwd: r.cwd,
        title: r.title,
        model: r.model,
        model_tokens: r.model_tokens,
        model_msgs: r.model_msgs,
        started: r.started,
        modified: r.modified,
        last: r.last,
        records: Rc::new(recs),
    })
}
