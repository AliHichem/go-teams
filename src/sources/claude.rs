//! The Claude Code source: running `claude` processes and their JSONL
//! transcripts under `~/.claude/projects/<cwd-slug>/<sessionId>.jsonl`.
//!
//! Binding a process to its transcript is a heuristic (verified against
//! Claude Code 2.1.351, 2026-12-27): there is no pid→session registry, and
//! the transcript file is only created at the first prompt. So a scan
//! claims, per process in pid order, the newest unclaimed `.jsonl` in the
//! process's slug directory; a process with no candidate is reported
//! pid-only until its first message lands. Two Claude sessions in one
//! worktree can therefore swap transcripts between polls as writes
//! alternate — the newest file is the best available signal.
//!
//! Subagent (sidechain) records live inside the same transcript file and
//! are skipped by the parser: they have no separate file for the feed's
//! subagent walk to read. Read-only.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, FixedOffset};
use serde::Deserialize;
use serde_json::Value;

use crate::source::{base, procs, Discovered, Kind, Source};
use crate::transcript::{Earlier, Parser, Reader, Record, State, TranscriptReader};

/// The Claude source, configured with the directories it reads.
pub struct Claude {
    /// Process table root (normally `/proc`).
    proc_root: PathBuf,
    /// Where Claude keeps project transcripts (normally
    /// `~/.claude/projects`).
    projects_root: PathBuf,
}

impl Claude {
    pub fn new(proc_root: impl Into<PathBuf>, projects_root: impl Into<PathBuf>) -> Self {
        Claude {
            proc_root: proc_root.into(),
            projects_root: projects_root.into(),
        }
    }

    /// Session transcripts in this worktree's slug directories, newest
    /// first by mtime. Filenames are bare session UUIDs (no timestamp), so
    /// `started` stays None.
    fn earlier_in(&self, cwd: &str, current: &str) -> Vec<Earlier> {
        let mut files: Vec<PathBuf> = Vec::new();
        for dir in slug_dirs(&self.projects_root, cwd) {
            let Ok(rd) = fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "jsonl") {
                    files.push(p);
                }
            }
        }
        files.sort_by_key(|p| std::cmp::Reverse(modified(p)));
        let mut seen = HashSet::new();
        files
            .into_iter()
            .filter(|p| {
                let s = p.to_string_lossy();
                s != current && seen.insert(s.into_owned())
            })
            .map(|p| Earlier {
                id: p
                    .file_stem()
                    .map(|x| x.to_string_lossy().chars().take(8).collect())
                    .unwrap_or_default(),
                path: p.to_string_lossy().into_owned(),
                started: None,
            })
            .collect()
    }
}

impl Source for Claude {
    fn kind(&self) -> Kind {
        Kind::Claude
    }

    /// Lists `claude` processes sorted by PID, each claiming the newest
    /// unclaimed transcript in its worktree's slug directory (see module
    /// docs). A process with no candidate gets an empty path.
    fn scan(&self) -> io::Result<Vec<Discovered>> {
        let mut claimed: HashSet<PathBuf> = HashSet::new();
        let mut out = Vec::new();
        for p in procs(&self.proc_root)? {
            if p.args.first().map(|a| base(a)) != Some("claude") {
                continue;
            }
            let path = self
                .candidates(&p.cwd)
                .into_iter()
                .find(|c| !claimed.contains(c))
                .map(|c| {
                    claimed.insert(c.clone());
                    c.to_string_lossy().into_owned()
                })
                .unwrap_or_default();
            out.push(Discovered {
                kind: Kind::Claude,
                pid: p.pid,
                cwd: p.cwd,
                path,
            });
        }
        Ok(out)
    }

    fn reader(&self, path: &str) -> Box<dyn TranscriptReader> {
        Box::new(Reader::new(path, ClaudeParser))
    }

    fn earlier(&self, cwd: &str, current: &str) -> Vec<Earlier> {
        self.earlier_in(cwd, current)
    }
}

impl Claude {
    /// Transcript files for `cwd`, newest first by mtime.
    fn candidates(&self, cwd: &str) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = Vec::new();
        for dir in slug_dirs(&self.projects_root, cwd) {
            let Ok(rd) = fs::read_dir(&dir) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "jsonl") {
                    files.push(p);
                }
            }
        }
        files.sort_by_key(|p| std::cmp::Reverse(modified(p)));
        files.dedup();
        files
    }
}

fn modified(p: &Path) -> SystemTime {
    fs::metadata(p)
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// Directories Claude uses for a worktree: the cwd with `/` and `.`
/// replaced by `-`, prefixed with `-` (`/app/x.y` → `-app-x-y`). Versions
/// differ on `_`, so the underscore-folded variant is tried too; callers
/// dedupe and tolerate missing directories.
fn slug_dirs(root: &Path, cwd: &str) -> Vec<PathBuf> {
    let base = cwd.trim_matches('/').replace('/', "-").replace('.', "-");
    let folded = base.replace('_', "-");
    let mut out = vec![root.join(format!("-{base}"))];
    if folded != base {
        out.push(root.join(format!("-{folded}")));
    }
    out
}

#[derive(Deserialize)]
struct Wire {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(rename = "sessionId", default)]
    session_id: Option<String>,
    #[serde(rename = "isSidechain", default)]
    is_sidechain: bool,
    #[serde(rename = "isMeta", default)]
    is_meta: bool,
    timestamp: Option<String>,
    cwd: Option<String>,
    title: Option<String>,
    #[serde(rename = "customTitle")]
    custom_title: Option<String>,
    message: Option<WireMessage>,
}

#[derive(Deserialize)]
struct WireUsage {
    #[serde(default)]
    input_tokens: Option<u64>,
    #[serde(default)]
    output_tokens: Option<u64>,
    #[serde(default)]
    cache_creation_input_tokens: Option<u64>,
    #[serde(default)]
    cache_read_input_tokens: Option<u64>,
}

impl WireUsage {
    fn total(&self) -> u64 {
        self.input_tokens.unwrap_or(0)
            + self.output_tokens.unwrap_or(0)
            + self.cache_creation_input_tokens.unwrap_or(0)
            + self.cache_read_input_tokens.unwrap_or(0)
    }
}

#[derive(Deserialize)]
struct WireMessage {
    role: Option<String>,
    content: Option<Value>,
    model: Option<String>,
    usage: Option<WireUsage>,
}

/// Parses Claude transcript lines: `user`/`assistant` records of the main
/// chain produce conversation entries. Meta records (local-command
/// caveats) and sidechain records are skipped.
struct ClaudeParser;

impl Parser for ClaudeParser {
    fn apply(&mut self, line: &[u8], st: &mut State, out: &mut Vec<Record>) {
        let Ok(w) = serde_json::from_slice::<Wire>(line) else {
            return;
        };
        let ts = w
            .timestamp
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok());
        if st.started.is_none() {
            st.started = ts;
        }
        if let Some(id) = &w.session_id {
            if !id.is_empty() {
                st.id = id.clone();
            }
        }
        if let Some(cwd) = &w.cwd {
            if !cwd.is_empty() {
                st.cwd = cwd.clone();
            }
        }
        match w.kind.as_str() {
            "custom-title" => {
                st.title = w.custom_title.or(w.title).unwrap_or_default();
            }
            "user" | "assistant" if !w.is_sidechain && !w.is_meta => {
                let Some(m) = w.message else { return };
                let role = m.role.unwrap_or_else(|| w.kind.clone());
                if role == "assistant" {
                    if let Some(model) = &m.model {
                        if !model.is_empty() {
                            st.model = model.clone();
                            *st.model_msgs.entry(model.clone()).or_default() += 1;
                            let tokens = m.usage.as_ref().map(WireUsage::total).unwrap_or(0);
                            if tokens > 0 {
                                *st.model_tokens.entry(model.clone()).or_default() += tokens;
                            }
                        }
                    }
                }
                let (text, tools, tool_result) = message_body(m.content.as_ref());
                let turn_role = if tool_result { "toolResult" } else { &role };
                if matches!(turn_role, "user" | "assistant" | "toolResult") {
                    st.last = crate::transcript::Turn {
                        role: turn_role.to_string(),
                        tool_calls: tools,
                    };
                }
                append_record(out, ts, turn_role.to_string(), text);
            }
            _ => {}
        }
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

/// A message's text, whether it calls tools, and whether it is a tool
/// result. Content is a plain string or a block array: `text` blocks are
/// joined by newlines, `tool_use` blocks mark tool calls, and
/// `tool_result` blocks contribute their text. Thinking and image blocks
/// are dropped.
fn message_body(raw: Option<&Value>) -> (String, bool, bool) {
    fn block_text(v: &Value) -> String {
        match v {
            Value::String(s) => s.clone(),
            Value::Array(parts) => parts
                .iter()
                .filter(|p| p.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        }
    }
    match raw {
        None | Some(Value::Null) => (String::new(), false, false),
        Some(Value::String(s)) => (s.clone(), false, false),
        Some(Value::Array(parts)) => {
            let mut text = String::new();
            let mut tools = false;
            let mut tool_result = false;
            for p in parts {
                match p.get("type").and_then(Value::as_str) {
                    Some("tool_use") => tools = true,
                    Some("text") => {
                        if !text.is_empty() {
                            text.push('\n');
                        }
                        text.push_str(p.get("text").and_then(Value::as_str).unwrap_or(""));
                    }
                    Some("tool_result") => {
                        tool_result = true;
                        if let Some(c) = p.get("content") {
                            let t = block_text(c);
                            if !t.is_empty() {
                                if !text.is_empty() {
                                    text.push('\n');
                                }
                                text.push_str(&t);
                            }
                        }
                    }
                    _ => {}
                }
            }
            (text, tools, tool_result)
        }
        Some(_) => (String::new(), false, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::fs::symlink;

    fn source(root: &Path) -> Claude {
        Claude::new(root, root.join("projects"))
    }

    fn line(f: &mut fs::File, s: &str) {
        writeln!(f, "{s}").unwrap();
    }

    #[test]
    fn parser_keeps_main_chain_and_sums_usage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.jsonl");
        let mut f = fs::File::create(&path).unwrap();
        line(&mut f, r#"{"type":"mode","sessionId":"u1"}"#);
        line(
            &mut f,
            r#"{"type":"user","isMeta":true,"cwd":"/app/x","message":{"role":"user","content":"caveat"},"timestamp":"2026-12-24T00:00:00Z"}"#,
        );
        line(
            &mut f,
            r#"{"type":"user","cwd":"/app/x","sessionId":"u1","message":{"role":"user","content":"hi"},"timestamp":"2026-12-24T00:01:00Z"}"#,
        );
        line(
            &mut f,
            r#"{"type":"assistant","message":{"role":"assistant","model":"claude-x","content":[{"type":"thinking","thinking":"secret"},{"type":"text","text":"hello"},{"type":"tool_use","name":"Read"}],"usage":{"input_tokens":10,"output_tokens":5,"cache_read_input_tokens":2,"cache_creation_input_tokens":3},"timestamp":"2026-12-24T00:02:00Z"}}"#,
        );
        // Sidechain (subagent) records never reach the main conversation.
        line(
            &mut f,
            r#"{"type":"assistant","isSidechain":true,"message":{"role":"assistant","model":"claude-x","content":"side"},"timestamp":"2026-12-24T00:03:00Z"}"#,
        );
        drop(f);
        let s = source(dir.path()).load(&path).unwrap();
        assert_eq!(s.id, "u1");
        assert_eq!(s.cwd, "/app/x");
        assert_eq!(s.model, "claude-x");
        assert_eq!(s.model_tokens["claude-x"], 20);
        assert_eq!(s.model_msgs["claude-x"], 1);
        let texts: Vec<&str> = s.records.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(texts, ["hi", "hello"]);
        assert_eq!(s.last.role, "assistant");
        assert!(s.last.tool_calls);
    }

    #[test]
    fn parser_maps_tool_results_to_toolresult_turns() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.jsonl");
        let mut f = fs::File::create(&path).unwrap();
        line(
            &mut f,
            r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"file body"}]},"timestamp":"2026-12-24T00:01:00Z"}"#,
        );
        drop(f);
        let s = source(dir.path()).load(&path).unwrap();
        assert_eq!(s.records.len(), 1);
        assert_eq!(s.records[0].role, "toolResult");
        assert_eq!(s.records[0].text, "file body");
        assert_eq!(s.last.role, "toolResult");
    }

    fn fake_claude(root: &Path, pid: u32, cwd: &str) {
        let dir = root.join(pid.to_string());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("cmdline"), b"claude\0").unwrap();
        symlink(cwd, dir.join("cwd")).unwrap();
    }

    fn transcript(root: &Path, slug: &str, name: &str) -> PathBuf {
        let dir = root.join("projects").join(slug);
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        fs::write(&p, "{}\n").unwrap();
        p
    }

    #[test]
    fn scan_claims_newest_unclaimed_transcript_per_process() {
        let dir = tempfile::tempdir().unwrap();
        let proc = dir.path().join("proc");
        let old = transcript(dir.path(), "-app-x", "11111111-old.jsonl");
        std::thread::sleep(std::time::Duration::from_millis(5));
        let new = transcript(dir.path(), "-app-x", "22222222-new.jsonl");
        fake_claude(&proc, 100, "/app/x");
        fake_claude(&proc, 200, "/app/x");
        fake_claude(&proc, 300, "/app/nowhere");

        let src = Claude::new(&proc, dir.path().join("projects"));
        let got = src.scan().unwrap();
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].kind, Kind::Claude);
        assert_eq!(got[0].path, new.to_string_lossy());
        assert_eq!(got[1].path, old.to_string_lossy());
        assert_eq!(got[2].path, "");
    }

    #[test]
    fn earlier_lists_slug_dir_newest_first_excluding_current() {
        let dir = tempfile::tempdir().unwrap();
        let a = transcript(dir.path(), "-app-x", "aaaaaaaa-1.jsonl");
        std::thread::sleep(std::time::Duration::from_millis(5));
        let b = transcript(dir.path(), "-app-x", "bbbbbbbb-2.jsonl");

        let src = source(dir.path());
        let got = src.earlier("/app/x", &b.to_string_lossy());
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].path, a.to_string_lossy());
        assert_eq!(got[0].id, "aaaaaaaa");
        assert!(src.earlier("/app/missing", "").is_empty());
    }
}
