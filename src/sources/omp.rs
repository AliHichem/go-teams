//! The omp source: running omp processes and their JSONL transcripts.
//!
//! Discovery scans `/proc`: a session is an omp process (internal
//! `omp __omp_*` workers are not). Its transcript is the one omp writes
//! now, from omp's terminal map (`~/.omp/agent/terminal-sessions`); the
//! `--restore` argv path is only the fallback, because a process that
//! starts a new session keeps its launch argv. A process with neither is
//! reported with an empty path. Transcripts live under
//! `~/.omp/agent/sessions/<cwd-slug>/`; a subagent's transcript is
//! `<parent-session-stem>/<Name>.jsonl` beside the parent's file, with the
//! parent's path in its `parentSession` header. Read-only.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{DateTime, FixedOffset, NaiveDateTime};
use serde::Deserialize;
use serde_json::Value;

use crate::source::{base, Discovered, Kind, Source};
use crate::transcript::{Parser, Reader, Record, State, TranscriptReader};

/// Device major of Linux pseudo-terminals (/dev/pts/N).
const PTS_MAJOR: i64 = 136;

/// The omp source, configured with the directories it reads.
pub struct Omp {
    /// Process table root (normally `/proc`).
    proc_root: PathBuf,
    /// omp's terminal-to-transcript map (normally
    /// `~/.omp/agent/terminal-sessions`); empty disables it.
    term_dir: PathBuf,
    /// Where omp keeps every session transcript (normally
    /// `~/.omp/agent/sessions`).
    sessions_root: PathBuf,
}

impl Omp {
    pub fn new(
        proc_root: impl Into<PathBuf>,
        term_dir: impl Into<PathBuf>,
        sessions_root: impl Into<PathBuf>,
    ) -> Self {
        Omp {
            proc_root: proc_root.into(),
            term_dir: term_dir.into(),
            sessions_root: sessions_root.into(),
        }
    }

    /// Transcripts under the sessions root for the worktree at `cwd`,
    /// newest first. `current` is left out: it is the session already
    /// shown. Files that are not `.jsonl` are skipped.
    fn earlier_in(&self, cwd: &str, current: &str) -> Vec<crate::transcript::Earlier> {
        let dir = self.sessions_root.join(slug(cwd));
        let Ok(rd) = fs::read_dir(&dir) else {
            return Vec::new();
        };
        let mut names: Vec<String> = rd
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.ends_with(".jsonl"))
            .collect();
        // File names start with a UTC timestamp, so name order is time order.
        names.sort_unstable_by(|a, b| b.cmp(a));
        names
            .into_iter()
            .filter_map(|name| {
                let path = dir.join(&name);
                if path.to_string_lossy() == current {
                    return None;
                }
                let stem = name.trim_end_matches(".jsonl");
                let (ts, id) = stem.split_once('_').unwrap_or((stem, ""));
                Some(crate::transcript::Earlier {
                    path: path.to_string_lossy().into_owned(),
                    started: parse_started(ts),
                    id: id.chars().take(8).collect(),
                })
            })
            .collect()
    }
}

impl Source for Omp {
    fn kind(&self) -> Kind {
        Kind::Omp
    }

    /// Lists the omp sessions under the process root, sorted by PID.
    /// Processes that exit or belong to another user during the scan are
    /// skipped.
    fn scan(&self) -> io::Result<Vec<Discovered>> {
        scan(&self.proc_root, &self.term_dir)
    }

    fn reader(&self, path: &str) -> Box<dyn TranscriptReader> {
        Box::new(Reader::new(path, OmpParser))
    }

    fn earlier(&self, cwd: &str, current: &str) -> Vec<crate::transcript::Earlier> {
        self.earlier_in(cwd, current)
    }

    fn subagent_paths(&self, parents: &[String]) -> HashMap<String, Vec<String>> {
        let mut out: HashMap<String, Vec<String>> = HashMap::new();
        for p in parents {
            if p.is_empty() {
                continue;
            }
            let subs = subagent_list(p);
            if !subs.is_empty() {
                out.insert(p.clone(), subs);
            }
        }
        out
    }
}

/// Lists the omp sessions under `proc_root`, sorted by PID. `term_dir` is
/// omp's terminal-to-transcript map; empty disables it.
fn scan(proc_root: &Path, term_dir: &Path) -> io::Result<Vec<Discovered>> {
    let mut out = Vec::new();
    for e in fs::read_dir(proc_root)? {
        let e = e?;
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if !e.file_type()?.is_dir() {
            continue;
        }
        let dir = e.path();
        let raw = match fs::read(dir.join("cmdline")) {
            Ok(raw) => raw,
            Err(err) if skip(&err) => continue,
            Err(err) => return Err(err),
        };
        let args = split_args(&raw);
        if !is_session(&args) {
            continue;
        }
        let cwd = match fs::read_link(dir.join("cwd")) {
            Ok(p) => p.to_string_lossy().into_owned(),
            Err(err) if skip(&err) => continue,
            Err(err) => return Err(err),
        };
        let path = transcript_path(&dir, term_dir, &args);
        out.push(Discovered { kind: Kind::Omp, pid, cwd, path });
    }
    out.sort_by_key(|p| p.pid);
    Ok(out)
}

/// Transcript the process at `proc_dir` writes. omp rewrites
/// `terminal-sessions/pts-<n>` when a session starts, so the map names the
/// current transcript even after a new session replaced the one in argv.
/// Without a map entry it falls back to `--restore`, or "" when there is none.
fn transcript_path(proc_dir: &Path, term_dir: &Path, args: &[String]) -> String {
    if let Some(n) = pts_number(proc_dir) {
        let p = terminal_transcript(term_dir, n);
        if !p.is_empty() {
            return p;
        }
    }
    restore_path(args).unwrap_or_default().to_string()
}

/// Pseudo-terminal number of the process at `proc_dir`, from the `tty_nr` field
/// of its stat file. None when the process has no pts.
fn pts_number(proc_dir: &Path) -> Option<i64> {
    let raw = fs::read(proc_dir.join("stat")).ok()?;
    // comm is in parentheses and may contain spaces or ')'; fields follow the last one.
    let i = raw.iter().rposition(|&b| b == b')')?;
    let text = String::from_utf8_lossy(&raw[i + 1..]);
    let f: Vec<&str> = text.split_whitespace().collect();
    if f.len() < 5 {
        // state, ppid, pgrp, session, tty_nr
        return None;
    }
    let dev: i64 = f[4].parse().ok()?;
    // Linux new_encode_dev layout.
    let major = (dev >> 8) & 0xfff;
    let minor = (dev & 0xff) | ((dev >> 12) & 0xfff00);
    (major == PTS_MAJOR).then_some(minor)
}

/// Transcript on line 2 of `term_dir/pts-<n>`, or "" when there is no such
/// file. Line 1 is the cwd.
fn terminal_transcript(term_dir: &Path, n: i64) -> String {
    if term_dir.as_os_str().is_empty() {
        return String::new();
    }
    let Ok(raw) = fs::read_to_string(term_dir.join(format!("pts-{n}"))) else {
        return String::new();
    };
    let lines: Vec<&str> = raw.split('\n').collect();
    if lines.len() < 2 {
        return String::new();
    }
    let p = lines[1].trim();
    if !p.starts_with('/') {
        return String::new();
    }
    p.to_string()
}

/// Whether a /proc read failed only because the process went away or is not
/// ours to read.
fn skip(err: &io::Error) -> bool {
    matches!(
        err.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
    )
}

/// Splits a `/proc/<pid>/cmdline` buffer, which is NUL-terminated per argument.
fn split_args(raw: &[u8]) -> Vec<String> {
    let s = String::from_utf8_lossy(raw);
    let s = s.strip_suffix('\0').unwrap_or(&s);
    if s.is_empty() {
        return Vec::new();
    }
    s.split('\0').map(str::to_string).collect()
}

/// Whether argv is an omp session. Internal workers started as `omp __omp_*`
/// are not sessions.
fn is_session(args: &[String]) -> bool {
    let Some(first) = args.first() else {
        return false;
    };
    if base(first) != "omp" {
        return false;
    }
    args.get(1).is_none_or(|a| !a.starts_with("__omp_"))
}

/// Transcript named by `--restore`, in either the `--restore <path>` or
/// `--restore=<path>` form.
fn restore_path(args: &[String]) -> Option<&str> {
    for (i, a) in args.iter().enumerate() {
        if a == "--restore" {
            if let Some(next) = args.get(i + 1) {
                return Some(next);
            }
        }
        if let Some(v) = a.strip_prefix("--restore=") {
            return Some(v);
        }
    }
    None
}

/// Directory name omp gives a worktree's transcripts: the cwd with each `/`
/// replaced by `-`, wrapped in `--` (`/app/x` is `--app-x--`).
fn slug(cwd: &str) -> PathBuf {
    PathBuf::from(format!("--{}--", cwd.trim_matches('/').replace('/', "-")))
}

/// Parses a file-name timestamp such as `2026-11-23T00-20-01-855Z`, whose
/// time colons are dashes. None when it does not parse.
fn parse_started(ts: &str) -> Option<DateTime<FixedOffset>> {
    let iso = format!("{}:{}:{}", ts.get(..13)?, ts.get(14..16)?, ts.get(17..19)?);
    NaiveDateTime::parse_from_str(&iso, "%Y-%m-%dT%H:%M:%S")
        .ok()
        .map(|t| t.and_utc().fixed_offset())
}

/// The subagent transcripts of the session at `parent_path`, sorted by file
/// name: `<parent-session-stem>/<Name>.jsonl` beside the parent's file.
/// Only `.jsonl` files whose stem is not `changes` can be subagents; the
/// header check in [`crate::model`] keeps change logs out. Missing
/// directories and read errors yield an empty list.
fn subagent_list(parent_path: &str) -> Vec<String> {
    let parent = Path::new(parent_path);
    let Some(stem) = parent.file_stem() else {
        return Vec::new();
    };
    let dir: PathBuf = parent.with_file_name(stem);
    let Ok(rd) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut paths: Vec<String> = rd
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.ends_with(".jsonl") && n != "changes.jsonl")
        .map(|n| dir.join(n).to_string_lossy().into_owned())
        .collect();
    paths.sort_unstable();
    paths
}

#[derive(Deserialize)]
struct Wire {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(rename = "parentSession", default)]
    parent_session: Option<String>,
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

/// Parses omp transcript lines: only `message` and `custom_message`
/// records produce conversation entries; other record types update the
/// header state or are skipped.
struct OmpParser;

impl Parser for OmpParser {
    fn apply(&mut self, line: &[u8], st: &mut State, out: &mut Vec<Record>) {
        // A line that does not match the wire shape is skipped, as in the Go reader.
        let Ok(w) = serde_json::from_slice::<Wire>(line) else {
            return;
        };
        let ts = w
            .timestamp
            .as_deref()
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok());
        match w.kind.as_str() {
            "session" => {
                st.id = w.id.unwrap_or_default();
                st.parent_session = w.parent_session.unwrap_or_default();
                st.cwd = w.cwd.unwrap_or_default();
                st.started = ts;
            }
            "title" => st.title = w.title.unwrap_or_default(),
            "message" => {
                let Some(m) = w.message else { return };
                let role = m.role.unwrap_or_default();
                if role == "assistant" {
                    if let Some(model) = &m.model {
                        if !model.is_empty() {
                            st.model = model.clone();
                            *st.model_msgs.entry(model.clone()).or_default() += 1;
                            if let Some(tokens) = m.usage.as_ref().and_then(|u| u.total_tokens) {
                                if tokens > 0 {
                                    *st.model_tokens.entry(model.clone()).or_default() += tokens;
                                }
                            }
                        }
                    }
                }
                let (text, tools) = message_body(m.content.as_ref());
                if matches!(role.as_str(), "user" | "assistant" | "toolResult") {
                    st.last = crate::transcript::Turn { role: role.clone(), tool_calls: tools };
                }
                append_record(out, ts, role, text);
            }
            "custom" if w.custom_type.as_deref() == Some("session_exit") => {
                st.exited = true;
            }
            "custom_message" => {
                if let Some(Value::String(s)) = w.content {
                    append_record(out, ts, w.custom_type.unwrap_or_default(), s);
                }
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
    use std::os::unix::fs::symlink;

    fn source(root: &Path) -> Omp {
        Omp::new(root, "", root)
    }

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
        let s = source(dir.path()).load(&path).unwrap();
        assert_eq!(s.model, "claude-haiku-5-5");
        assert_eq!(s.model_tokens["claude-haiku-5-5"], 42);
        assert_eq!(s.model_msgs["claude-haiku-5-5"], 2);
        assert_eq!(s.id, "s1");
    }

    #[test]
    fn earlier_lists_worktree_transcripts_newest_first() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("--app-x--");
        std::fs::create_dir(&dir).unwrap();
        for name in [
            "2026-11-23T00-20-01-855Z_aaaaaaaa-1111.jsonl",
            "2026-12-24T06-56-31-000Z_bbbbbbbb-2222.jsonl",
            "2026-12-25T03-30-06-120Z_cccccccc-3333.jsonl",
            "2026-12-25T03-40-00-000Z_dddddddd-4444.jsonl.lock.os",
        ] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        let current = dir.join("2026-12-24T06-56-31-000Z_bbbbbbbb-2222.jsonl");
        let got = source(root.path()).earlier("/app/x", &current.to_string_lossy());
        let ids: Vec<&str> = got.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["cccccccc", "aaaaaaaa"]);
        assert_eq!(
            got[1].started.unwrap().to_rfc3339(),
            "2026-11-23T00:20:01+00:00"
        );
        assert!(source(root.path()).earlier("/app/missing", "").is_empty());
    }

    fn fake_proc(root: &Path, pid: u32, argv: &[&str], cwd: &str) {
        let dir = root.join(pid.to_string());
        fs::create_dir_all(&dir).unwrap();
        let mut raw = argv.join("\0");
        raw.push('\0');
        fs::write(dir.join("cmdline"), raw).unwrap();
        symlink(cwd, dir.join("cwd")).unwrap();
    }

    #[test]
    fn scan_finds_sessions_with_restore_paths() {
        let root = tempfile::tempdir().unwrap();
        let omp = "/home/agent/.local/share/omp";
        fake_proc(root.path(), 237760, &[omp, "--restore", "/s/david/a.jsonl"], "/app/david");
        fake_proc(root.path(), 109020, &[omp, "--restore=/s/mveek/b.jsonl"], "/app/mveek");
        fake_proc(root.path(), 239518, &["omp"], "/app/jon");
        fake_proc(root.path(), 240000, &["omp", "__omp_worker"], "/app/worker");
        let got = scan(root.path(), Path::new("")).unwrap();
        let want = vec![
            Discovered { kind: Kind::Omp, pid: 109020, cwd: "/app/mveek".into(), path: "/s/mveek/b.jsonl".into() },
            Discovered { kind: Kind::Omp, pid: 237760, cwd: "/app/david".into(), path: "/s/david/a.jsonl".into() },
            Discovered { kind: Kind::Omp, pid: 239518, cwd: "/app/jon".into(), path: String::new() },
        ];
        assert_eq!(got, want);
    }

    #[test]
    fn list_finds_subagent_files_only() {
        let dir = tempfile::tempdir().unwrap();
        let stem = dir.path().join("2026-01-01_abc");
        std::fs::create_dir(&stem).unwrap();
        std::fs::write(stem.join("Probe.jsonl"), "").unwrap();
        std::fs::write(stem.join("changes.jsonl"), "").unwrap();
        std::fs::write(stem.join("notes.txt"), "").unwrap();
        let parent = dir.path().join("2026-01-01_abc.jsonl");
        let got = subagent_list(&parent.to_string_lossy());
        assert_eq!(got.len(), 1);
        assert!(got[0].ends_with("Probe.jsonl"));
    }

    #[test]
    fn list_missing_dir_is_empty() {
        assert!(subagent_list("/nope/missing.jsonl").is_empty());
    }
}
