//! The Cursor source: running Cursor Agent CLI processes and their
//! JSONL transcript mirrors under
//! `~/.muse/projects/<cwd-slug>/agent-transcripts/<chatId>/<chatId>.jsonl`
//! (the CLI home moves with `$CURSOR_CONFIG_DIR`; the projects tree with
//! `$CURSOR_DATA_DIR` when set).
//!
//! Scope is the terminal agent (`agent`, formerly `cursor-agent`), the
//! analogue of the claude/codex processes. Cursor IDE chats are not
//! covered: they live in SQLite (`state.vscdb`, `cursorDiskKV`) inside the
//! Electron app, with no per-chat process to bind, and the CLI's own
//! `store.db` blob graph (protobuf) is what the mirror was generated
//! from — the mirror is the readable copy.
//!
//! Binding a process to its transcript is a heuristic, mirroring the
//! Claude source: there is no pid→session registry, so a scan claims,
//! per process in pid order, the newest unclaimed transcript in the
//! process's slug directory (newest mirrors are what a live CLI writes;
//! the process cwd itself may come from `source::procs`' ancestor
//! fallback when the Node CLI's cwd link is unreadable — see there).
//! Two Cursor sessions in one worktree can therefore swap transcripts
//! between polls as writes alternate. The slug is the cwd with every
//! non-alphanumeric run replaced by `-`, trimmed (current builds); the
//! leading-dash and Claude-style variants older builds used are tried
//! too. Subagent mirrors live at `<parentChatId>/subagents/<id>.jsonl`;
//! their parser derives `parent_session` from the path so the feed's
//! subagent walk links them. The mirror carries no model or token
//! counts, so those stay empty (the title and cwd are folded in from
//! the chat's `meta.json` sidecar at `load`). Read-only.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, FixedOffset, NaiveDateTime, TimeZone};
use serde::Deserialize;
use serde_json::Value;

use crate::source::{base, procs, Discovered, Kind, Source};
use crate::transcript::{Earlier, Parser, Reader, Record, State, TranscriptReader};

/// The Cursor source, configured with the directories it reads.
pub struct Cursor {
    /// Process table root (normally `/proc`).
    proc_root: PathBuf,
    /// Where projects live (normally `~/.muse/projects`).
    projects_root: PathBuf,
    /// Where per-chat sidecars live (normally `~/.muse/chats`).
    chats_root: PathBuf,
}

/// First argv values that are not a session pane: `agent acp` serves the
/// editor over ACP (its sessions live outside the projects mirror), and
/// the rest are one-shot account/version commands.
const NON_SESSION_FIRST_ARGS: [&str; 9] = [
    "--version",
    "-v",
    "--help",
    "-h",
    "help",
    "update",
    "login",
    "logout",
    "auth",
];

impl Cursor {
    pub fn new(
        proc_root: impl Into<PathBuf>,
        projects_root: impl Into<PathBuf>,
        chats_root: impl Into<PathBuf>,
    ) -> Self {
        Cursor {
            proc_root: proc_root.into(),
            projects_root: projects_root.into(),
            chats_root: chats_root.into(),
        }
    }

    /// Transcript files for `cwd`, newest first by mtime. Both layouts
    /// are collected: flat `<id>.jsonl` files directly in
    /// `agent-transcripts/` and `<id>/<id>.jsonl` (or `agent-<id>/…`)
    /// one level down. Subagent files under `<id>/subagents/` are not
    /// live candidates.
    fn candidates(&self, cwd: &str) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = Vec::new();
        for dir in slug_dirs(&self.projects_root, cwd) {
            let transcripts = dir.join("agent-transcripts");
            let Ok(rd) = fs::read_dir(&transcripts) else {
                continue;
            };
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "jsonl") && p.is_file() {
                    files.push(p);
                } else if p.is_dir() {
                    if let Ok(inner) = fs::read_dir(&p) {
                        for e in inner.flatten() {
                            let q = e.path();
                            if q.extension().is_some_and(|x| x == "jsonl") && q.is_file() {
                                files.push(q);
                            }
                        }
                    }
                }
            }
        }
        files.sort_by_key(|p| std::cmp::Reverse(modified(p)));
        files.dedup();
        files
    }

    /// The chat sidecar `meta.json` (`{title, cwd}`) for a session id,
    /// found under `chats/<md5-of-workspace>/<id>/`.
    fn chat_meta(&self, id: &str) -> (String, String) {
        if id.is_empty() {
            return (String::new(), String::new());
        }
        let Ok(rd) = fs::read_dir(&self.chats_root) else {
            return (String::new(), String::new());
        };
        for e in rd.flatten() {
            let p = e.path().join(id).join("meta.json");
            let Ok(text) = fs::read_to_string(p) else {
                continue;
            };
            let Ok(v) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            let get = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            return (get("title"), get("cwd"));
        }
        (String::new(), String::new())
    }
}

impl Source for Cursor {
    fn kind(&self) -> Kind {
        Kind::Cursor
    }

    /// Lists `agent`/`cursor-agent` processes sorted by PID, each
    /// claiming the newest unclaimed transcript in its worktree's slug
    /// directory (see module docs). One-shot subcommands are skipped.
    fn scan(&self) -> io::Result<Vec<Discovered>> {
        let mut claimed: HashSet<PathBuf> = HashSet::new();
        let mut out = Vec::new();
        for p in procs(&self.proc_root)? {
            if !matches!(
                p.args.first().map(|a| base(a)),
                Some("agent" | "cursor-agent")
            ) {
                continue;
            }
            if matches!(p.args.get(1).map(String::as_str), Some(a) if NON_SESSION_FIRST_ARGS.contains(&a) || a == "acp")
            {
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
                kind: Kind::Cursor,
                pid: p.pid,
                cwd: p.cwd,
                path,
            });
        }
        Ok(out)
    }

    fn reader(&self, path: &str) -> Box<dyn TranscriptReader> {
        Box::new(Reader::new(path, CursorParser::for_path(path)))
    }

    fn earlier(&self, cwd: &str, current: &str) -> Vec<Earlier> {
        let mut seen = HashSet::new();
        self.candidates(cwd)
            .into_iter()
            .filter(|p| {
                let s = p.to_string_lossy();
                s != current && seen.insert(s.into_owned())
            })
            .map(|p| Earlier {
                id: session_id_of(&p).chars().take(8).collect(),
                path: p.to_string_lossy().into_owned(),
                started: None,
            })
            .collect()
    }

    fn subagent_paths(&self, parents: &[String]) -> HashMap<String, Vec<String>> {
        let mut out = HashMap::new();
        for parent in parents {
            let dir = Path::new(parent).parent().map(|d| d.join("subagents"));
            let Some(dir) = dir else { continue };
            let Ok(rd) = fs::read_dir(&dir) else { continue };
            let paths: Vec<String> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "jsonl") && p.is_file())
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            if !paths.is_empty() {
                out.insert(parent.clone(), paths);
            }
        }
        out
    }

    /// Reads a transcript in full, folding the chat sidecar's title and
    /// cwd in when the mirror itself carries neither.
    fn load(&self, path: &Path) -> io::Result<crate::transcript::Session> {
        let mut r = self.reader(&path.to_string_lossy());
        let mut s = crate::transcript::load_with(path, &mut *r)?;
        if s.title.is_empty() || s.cwd.is_empty() {
            let (title, cwd) = self.chat_meta(&s.id);
            if s.title.is_empty() {
                s.title = title;
            }
            if s.cwd.is_empty() {
                s.cwd = cwd;
            }
        }
        Ok(s)
    }
}

fn modified(p: &Path) -> SystemTime {
    fs::metadata(p)
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// Directories Cursor uses for a worktree: the cwd with every
/// non-alphanumeric run replaced by `-` and trimmed (current builds),
/// plus the leading-dash variant and the older `/`→`-` forms (dots and
/// underscores kept, and folded). Callers dedupe and tolerate missing
/// directories.
fn slug_dirs(root: &Path, cwd: &str) -> Vec<PathBuf> {
    let mut slug = String::new();
    let mut dashed = false;
    for c in cwd.chars() {
        if c.is_alphanumeric() {
            slug.push(c);
            dashed = false;
        } else if !dashed && !slug.is_empty() {
            slug.push('-');
            dashed = true;
        }
    }
    let slug = slug.trim_matches('-');
    let flat = cwd.trim_matches('/').replace('/', "-");
    let folded = flat.replace(['.', '_'], "-");
    let mut names: Vec<String> = vec![slug.to_string(), format!("-{slug}")];
    for v in [format!("-{flat}"), format!("-{folded}")] {
        if !names.contains(&v) {
            names.push(v);
        }
    }
    names.into_iter().map(|n| root.join(n)).collect()
}

/// The session id a transcript path names: its file stem without an
/// `agent-` prefix (`agent-<uuid>.jsonl` exports name the same
/// conversation as `<uuid>.jsonl`).
fn session_id_of(p: &Path) -> String {
    let stem = p
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    stem.strip_prefix("agent-").unwrap_or(&stem).to_string()
}

#[derive(Deserialize)]
struct Wire {
    #[serde(rename = "type", default)]
    kind: Option<String>,
    role: Option<String>,
    message: Option<WireMessage>,
}

#[derive(Deserialize)]
struct WireMessage {
    content: Option<Value>,
}

/// Parses Cursor mirror lines: `{role, message:{content}}` records where
/// content is a string or parts (`text`, `tool_use`, `tool_result`,
/// thinking…). User text is unwrapped from its `<timestamp>` /
/// `<user_query>` envelope; the timestamp (minute precision, with UTC
/// offset) dates the record and the session start. `{type:"turn_ended"}`
/// lines mark the newest turn finished. System lines are skipped; the
/// mirror carries no model or usage, so neither is recorded.
struct CursorParser {
    id: String,
    parent_session: String,
    last_ts: Option<DateTime<FixedOffset>>,
}

impl CursorParser {
    fn for_path(path: &str) -> Self {
        let p = Path::new(path);
        // `<parentId>/subagents/<id>.jsonl`: the parent transcript is
        // the sibling `<parentId>/<parentId>.jsonl`.
        let mut parent_session = String::new();
        if p.parent()
            .and_then(|d| d.file_name())
            .is_some_and(|n| n == "subagents")
        {
            if let Some(grand) = p.parent().and_then(|d| d.parent()) {
                if let Some(pid) = grand.file_name() {
                    let parent = grand
                        .parent()
                        .unwrap_or(grand)
                        .join(pid)
                        .join(format!("{}.jsonl", pid.to_string_lossy()));
                    parent_session = parent.to_string_lossy().into_owned();
                }
            }
        }
        CursorParser {
            id: session_id_of(p),
            parent_session,
            last_ts: None,
        }
    }
}

impl Parser for CursorParser {
    fn apply(&mut self, line: &[u8], st: &mut State, out: &mut Vec<Record>) {
        if st.id.is_empty() && !self.id.is_empty() {
            st.id = self.id.clone();
        }
        if st.parent_session.is_empty() && !self.parent_session.is_empty() {
            st.parent_session = self.parent_session.clone();
        }
        let Ok(w) = serde_json::from_slice::<Wire>(line) else {
            return;
        };
        if w.kind.as_deref() == Some("turn_ended") {
            st.last = crate::transcript::Turn {
                role: "assistant".into(),
                tool_calls: false,
            };
            return;
        }
        let Some(role) = w.role.as_deref() else {
            return;
        };
        let content = w.message.and_then(|m| m.content).unwrap_or(Value::Null);
        match role {
            "system" => {}
            "user" => {
                let raw = extract_texts(&content).join("\n\n");
                if let Some(ts) = extract_timestamp_tag(&raw)
                    .as_deref()
                    .and_then(parse_prompt_ts)
                {
                    self.last_ts = Some(ts);
                    if st.started.is_none() {
                        st.started = Some(ts);
                    }
                }
                st.last = crate::transcript::Turn {
                    role: "user".into(),
                    tool_calls: false,
                };
                append_record(out, self.last_ts, "user".into(), clean_user_text(&raw));
            }
            "assistant" => {
                if let Value::String(s) = &content {
                    if !s.trim().is_empty() {
                        st.last = crate::transcript::Turn {
                            role: "assistant".into(),
                            tool_calls: false,
                        };
                        append_record(out, self.last_ts, "assistant".into(), s.clone());
                    }
                    return;
                }
                for (kind, part) in parts_of(&content) {
                    match kind {
                        "tool_use" => {
                            st.last = crate::transcript::Turn {
                                role: "assistant".into(),
                                tool_calls: true,
                            };
                        }
                        "tool_result" => {
                            st.last = crate::transcript::Turn {
                                role: "toolResult".into(),
                                tool_calls: false,
                            };
                            append_record(
                                out,
                                self.last_ts,
                                "toolResult".into(),
                                result_text(part),
                            );
                        }
                        "text" => {
                            let text = part.get("text").and_then(Value::as_str).unwrap_or("");
                            if !text.trim().is_empty() {
                                st.last = crate::transcript::Turn {
                                    role: "assistant".into(),
                                    tool_calls: false,
                                };
                                append_record(
                                    out,
                                    self.last_ts,
                                    "assistant".into(),
                                    text.to_string(),
                                );
                            }
                        }
                        _ => {}
                    }
                }
            }
            "tool" => {
                if let Value::String(s) = &content {
                    if !s.trim().is_empty() {
                        st.last = crate::transcript::Turn {
                            role: "toolResult".into(),
                            tool_calls: false,
                        };
                        append_record(out, self.last_ts, "toolResult".into(), s.clone());
                    }
                    return;
                }
                for (_kind, part) in parts_of(&content) {
                    let text = result_text(part);
                    if !text.trim().is_empty() {
                        st.last = crate::transcript::Turn {
                            role: "toolResult".into(),
                            tool_calls: false,
                        };
                        append_record(out, self.last_ts, "toolResult".into(), text);
                    }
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

/// Content parts as (kind, part) pairs; a plain string is one text part
/// and a part without a `type` is text. The synthetic string part borrows
/// from a caller-owned serialization, so string content is handled by
/// [`extract_texts`] instead.
fn parts_of(content: &Value) -> Vec<(&str, &Value)> {
    match content {
        Value::Array(parts) => parts
            .iter()
            .map(|part| {
                let kind = part.get("type").and_then(Value::as_str).unwrap_or("text");
                (kind, part)
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The joined text of a content value: a string passes through; an array
/// contributes its text parts (a part without a `type` is text).
fn extract_texts(content: &Value) -> Vec<String> {
    match content {
        Value::String(s) => vec![s.clone()],
        Value::Array(_) => parts_of(content)
            .into_iter()
            .filter(|(kind, _)| *kind == "text")
            .filter_map(|(_, part)| part.get("text").and_then(Value::as_str).map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

/// A tool result's text: its `content`/`result`/`output`/`text` value as
/// a string, an array's text parts joined, else empty.
fn result_text(part: &Value) -> String {
    for key in ["content", "result", "output", "text"] {
        if let Some(v) = part.get(key) {
            let t = value_text(v);
            if !t.is_empty() {
                return t;
            }
        }
    }
    String::new()
}

fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(_) => extract_texts(v).join("\n"),
        Value::Object(_) => v
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        _ => String::new(),
    }
}

/// User text with its mirror envelope removed: every `<timestamp>…`
/// element goes, and a `<user_query>…` element keeps only its inner
/// text. The result is trimmed.
fn clean_user_text(raw: &str) -> String {
    let mut text = raw.to_string();
    while let Some(start) = text.find("<timestamp>") {
        let Some(rel_end) = text[start..].find("</timestamp>") else {
            break;
        };
        let end = start + rel_end + "</timestamp>".len();
        text.replace_range(start..end, "");
    }
    if let (Some(start), Some(rel_end)) = (text.find("<user_query>"), text.find("</user_query>")) {
        let inner_start = start + "<user_query>".len();
        if inner_start <= rel_end {
            text = text[inner_start..rel_end].to_string();
        }
    }
    text.trim().to_string()
}

fn extract_timestamp_tag(raw: &str) -> Option<String> {
    let start = raw.find("<timestamp>")? + "<timestamp>".len();
    let end = raw[start..].find("</timestamp>")? + start;
    if end <= start {
        return None;
    }
    Some(raw[start..end].trim().to_string())
}

/// Parses a mirror prompt stamp — `Thursday, Sep 3, 2026, 6:52 AM
/// (UTC-7)` — into a fixed-offset time (minute precision, as written).
fn parse_prompt_ts(s: &str) -> Option<DateTime<FixedOffset>> {
    let rest = s.split_once(", ")?.1;
    let (stamp, offset) = match rest.split_once(" (UTC") {
        Some((stamp, off)) => {
            let off = off.trim_end_matches(')');
            let (sign, off) = match off.strip_prefix('-') {
                Some(o) => (-1i64, o),
                None => (1i64, off.strip_prefix('+').unwrap_or(off)),
            };
            let (h, m) = match off.split_once(':') {
                Some((h, m)) => (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?),
                None if off.is_empty() => (0, 0),
                None => (off.parse::<i64>().ok()?, 0),
            };
            (stamp, sign * (h * 3600 + m * 60))
        }
        None => (rest, 0),
    };
    let naive = NaiveDateTime::parse_from_str(stamp, "%b %d, %Y, %I:%M %p").ok()?;
    let offset = FixedOffset::east_opt(offset as i32)?;
    offset.from_local_datetime(&naive).single()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::fs::symlink;

    fn source(root: &Path) -> Cursor {
        Cursor::new(root.join("proc"), root.join("projects"), root.join("chats"))
    }

    fn line(f: &mut fs::File, s: &str) {
        writeln!(f, "{s}").unwrap();
    }

    fn transcript(root: &Path, slug: &str, rel: &str, id: &str) -> PathBuf {
        let p = root
            .join("projects")
            .join(slug)
            .join("agent-transcripts")
            .join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        let mut f = fs::File::create(&p).unwrap();
        line(
            &mut f,
            &format!(
                r#"{{"role":"user","message":{{"content":[{{"type":"text","text":"<timestamp>Thursday, Sep 3, 2026, 6:52 AM (UTC-7)</timestamp><user_query>hi</user_query>"}}]}}}}"#
            ),
        );
        let _ = id;
        p
    }

    #[test]
    fn parser_unwraps_prompts_and_tracks_tool_turns() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join("11111111-1111-1111-1111-111111111111.jsonl");
        let mut f = fs::File::create(&path).unwrap();
        line(
            &mut f,
            r#"{"role":"system","message":{"content":"ignored"}}"#,
        );
        line(
            &mut f,
            r#"{"role":"user","message":{"content":[{"type":"text","text":"<timestamp>Thursday, Sep 3, 2026, 6:52 AM (UTC-7)</timestamp>\n<user_query>\nfix it\n</user_query>"}]}}"#,
        );
        line(
            &mut f,
            r#"{"role":"assistant","message":{"content":[{"type":"thinking","text":"secret"},{"type":"text","text":"looking"},{"type":"tool_use","name":"Read","input":{"path":"a.rs"}}]}}"#,
        );
        line(
            &mut f,
            r#"{"role":"tool","message":{"content":[{"type":"tool_result","tool_use_id":"1","content":"file body"}]}}"#,
        );
        line(
            &mut f,
            r#"{"role":"assistant","message":{"content":[{"type":"text","text":"done"}]}}"#,
        );
        line(&mut f, r#"{"type":"turn_ended"}"#);
        drop(f);

        let s = source(dir.path()).load(&path).unwrap();
        assert_eq!(s.id, "11111111-1111-1111-1111-111111111111");
        let texts: Vec<(&str, &str)> = s
            .records
            .iter()
            .map(|r| (r.role.as_str(), r.text.as_str()))
            .collect();
        assert_eq!(
            texts,
            [
                ("user", "fix it"),
                ("assistant", "looking"),
                ("toolResult", "file body"),
                ("assistant", "done")
            ]
        );
        // The prompt stamp (UTC-7) dates the turn and the session start.
        assert_eq!(
            s.records[0].time.map(|t| t.to_rfc3339()),
            Some("2026-09-03T06:52:00-07:00".into())
        );
        assert_eq!(
            s.started.map(|t| t.to_rfc3339()),
            Some("2026-09-03T06:52:00-07:00".into())
        );
        assert_eq!(s.last.role, "assistant");
        assert!(!s.last.tool_calls);
        assert_eq!(crate::transcript::label_of(&s), "fix it");
    }

    #[test]
    fn parser_tool_call_without_reply_is_working_string_content_ok() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir
            .path()
            .join("22222222-2222-2222-2222-222222222222.jsonl");
        let mut f = fs::File::create(&path).unwrap();
        line(
            &mut f,
            r#"{"role":"user","message":{"content":"plain string prompt"}}"#,
        );
        line(
            &mut f,
            r#"{"role":"assistant","message":{"content":[{"type":"tool_use","name":"Shell","input":{"command":"ls"}}]}}"#,
        );
        drop(f);
        let s = source(dir.path()).load(&path).unwrap();
        assert_eq!(s.records.len(), 1);
        assert_eq!(s.records[0].text, "plain string prompt");
        assert_eq!(s.last.role, "assistant");
        assert!(s.last.tool_calls);
        assert!(s.records[0].time.is_none());
    }

    fn fake_agent(root: &Path, pid: u32, args: &[&str], cwd: &str) {
        let dir = root.join(pid.to_string());
        fs::create_dir_all(&dir).unwrap();
        let mut cmdline = args.join("\0");
        cmdline.push('\0');
        fs::write(dir.join("cmdline"), cmdline).unwrap();
        symlink(cwd, dir.join("cwd")).unwrap();
    }

    #[test]
    fn scan_claims_newest_transcript_in_slug_dir_and_skips_one_shots() {
        let dir = tempfile::tempdir().unwrap();
        let older = transcript(
            dir.path(),
            "app-x",
            "11111111-1111-1111-1111-111111111111/11111111-1111-1111-1111-111111111111.jsonl",
            "11111111",
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        let newest = transcript(
            dir.path(),
            "app-x",
            "22222222-2222-2222-2222-222222222222.jsonl",
            "22222222",
        );
        let proc_root = dir.path().join("proc");
        fake_agent(&proc_root, 100, &["agent"], "/app/x");
        fake_agent(&proc_root, 200, &["cursor-agent", "resume"], "/app/x");
        fake_agent(&proc_root, 300, &["agent", "--version"], "/app/x");
        fake_agent(&proc_root, 400, &["cursor"], "/app/x");

        let got = source(dir.path()).scan().unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].kind, Kind::Cursor);
        assert_eq!(got[0].path, newest.to_string_lossy());
        assert_eq!(got[1].path, older.to_string_lossy());
    }

    #[test]
    fn earlier_lists_slug_dir_newest_first_excluding_current() {
        let dir = tempfile::tempdir().unwrap();
        let a = transcript(
            dir.path(),
            "app-x",
            "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa/aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa.jsonl",
            "aaaaaaaa",
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        let b = transcript(dir.path(), "-app-x", "agent-bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb/agent-bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb.jsonl", "bbbbbbbb");

        let src = source(dir.path());
        let got = src.earlier("/app/x", &b.to_string_lossy());
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].path, a.to_string_lossy());
        assert_eq!(got[0].id, "aaaaaaaa");
        assert!(src.earlier("/app/missing", "").is_empty());
    }

    #[test]
    fn load_folds_sidecar_title_and_cwd_and_links_subagents() {
        let dir = tempfile::tempdir().unwrap();
        let parent = transcript(
            dir.path(),
            "app-x",
            "33333333-3333-3333-3333-333333333333/33333333-3333-3333-3333-333333333333.jsonl",
            "33333333",
        );
        let sub = transcript(dir.path(), "app-x", "33333333-3333-3333-3333-333333333333/subagents/44444444-4444-4444-4444-444444444444.jsonl", "44444444");
        let meta_dir = dir
            .path()
            .join("chats")
            .join("deadbeef")
            .join("33333333-3333-3333-3333-333333333333");
        fs::create_dir_all(&meta_dir).unwrap();
        fs::write(
            meta_dir.join("meta.json"),
            r#"{"schemaVersion":1,"title":"Fix the bug","cwd":"/app/x"}"#,
        )
        .unwrap();

        let src = source(dir.path());
        let s = src.load(&parent).unwrap();
        assert_eq!(s.title, "Fix the bug");
        assert_eq!(s.cwd, "/app/x");
        assert_eq!(crate::transcript::label_of(&s), "Fix the bug");

        let sub_s = src.load(&sub).unwrap();
        assert_eq!(sub_s.parent_session, parent.to_string_lossy());
        let parent_s = parent.to_string_lossy().into_owned();
        let paths = src.subagent_paths(std::slice::from_ref(&parent_s));
        assert_eq!(paths[parent_s.as_str()].len(), 1);
        assert_eq!(paths[parent_s.as_str()][0], sub.to_string_lossy());
    }

    #[test]
    fn prompt_stamp_parses_offsets() {
        assert_eq!(
            parse_prompt_ts("Thursday, Sep 3, 2026, 6:52 AM (UTC-7)").map(|t| t.to_rfc3339()),
            Some("2026-09-03T06:52:00-07:00".into())
        );
        assert_eq!(
            parse_prompt_ts("Friday, Dec 25, 2026, 11:05 PM (UTC+05:30)").map(|t| t.to_rfc3339()),
            Some("2026-12-25T23:05:00+05:30".into())
        );
        assert_eq!(
            parse_prompt_ts("Monday, Jan 5, 2026, 12:00 AM (UTC)").map(|t| t.to_rfc3339()),
            Some("2026-01-05T00:00:00+00:00".into())
        );
        assert!(parse_prompt_ts("Tue").is_none());
        let _ = slug_dirs(Path::new("/p"), "/app/x.y_z");
    }
}
