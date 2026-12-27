//! The Codex source: running `codex` processes and their rollout
//! transcripts under `$CODEX_HOME/sessions/YYYY/MM/DD/rollout-<ts>-<uuid>.jsonl`
//! (default `$CODEX_HOME` is `~/.codex`).
//!
//! Binding a process to its transcript is a heuristic, mirroring the
//! Claude source: Codex keeps no pid→session registry readable here, so a
//! scan claims, per process in pid order, the newest unclaimed rollout
//! whose `session_meta` cwd equals the process's cwd. A process with no
//! candidate is reported pid-only. Two Codex sessions in one worktree can
//! therefore swap transcripts between polls as writes alternate — the
//! newest file is the best available signal. The `session_meta` cwd is
//! cached per file (mtime+length keyed) because the feed polls every
//! 500 ms and the sessions tree is unbounded.
//!
//! Rollout lines are envelopes `{timestamp, type, payload}` (verified
//! against openai/codex `rust-v0.42.0` protocol types, 2026-12-27):
//! `session_meta` carries id+cwd, `turn_context` the active model,
//! `response_item` the conversation (messages, tool calls and their
//! outputs; reasoning is dropped), and `event_msg` `token_count` events
//! carry cumulative usage, attributed by delta to the current model.
//! Injected user payloads (`<environment_context>` / `<user_instructions>`)
//! and system/developer messages are skipped, as are the `event_msg`
//! user/agent message duplicates of the response items. Thread titles
//! live outside the rollout, in `session_index.jsonl`; `load` folds the
//! newest name for the session id into the parsed title.
//!
//! Subagents (spawned threads) write their own rollouts but run inside
//! the parent process with no separate transcript link this source can
//! walk, so `subagent_paths` stays at its default-empty value. Archived
//! sessions (`archived_sessions/`) join the earlier-sessions list but are
//! never claimed by a live process. Read-only.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, FixedOffset, NaiveDateTime, TimeZone, Utc};
use serde::Deserialize;
use serde_json::Value;

use crate::source::{base, procs, Discovered, Kind, Source};
use crate::transcript::{Earlier, Parser, Reader, Record, Session, State, TranscriptReader};

/// The Codex source, configured with the directories it reads.
pub struct Codex {
    /// Process table root (normally `/proc`).
    proc_root: PathBuf,
    /// Codex home (normally `~/.codex`): `sessions/`, `archived_sessions/`
    /// and `session_index.jsonl` live under it.
    home: PathBuf,
    /// Rollout path → (mtime, length, session_meta cwd); "" when unreadable.
    meta_cache: RefCell<HashMap<PathBuf, (SystemTime, u64, String)>>,
}

impl Codex {
    pub fn new(proc_root: impl Into<PathBuf>, home: impl Into<PathBuf>) -> Self {
        Codex {
            proc_root: proc_root.into(),
            home: home.into(),
            meta_cache: RefCell::new(HashMap::new()),
        }
    }

    fn sessions_root(&self) -> PathBuf {
        self.home.join("sessions")
    }

    fn archived_root(&self) -> PathBuf {
        self.home.join("archived_sessions")
    }

    /// Rollout files under `root`, newest first by mtime.
    fn rollouts(&self, root: &Path) -> Vec<PathBuf> {
        let mut files = Vec::new();
        collect_rollouts(root, &mut files);
        files.sort_by_key(|p| std::cmp::Reverse(modified(p)));
        files
    }

    /// The cwd in a rollout's first-line `session_meta`; cached by
    /// (mtime, length) so repeat polls do not re-read the head.
    fn meta_cwd(&self, path: &Path) -> String {
        let Ok(md) = fs::metadata(path) else {
            return String::new();
        };
        let stamp = (md.modified().unwrap_or(SystemTime::UNIX_EPOCH), md.len());
        {
            let cache = self.meta_cache.borrow();
            if let Some((m, l, cwd)) = cache.get(path) {
                if (*m, *l) == stamp {
                    return cwd.clone();
                }
            }
        }
        let cwd = read_meta_cwd(path);
        self.meta_cache
            .borrow_mut()
            .insert(path.to_path_buf(), (stamp.0, stamp.1, cwd.clone()));
        cwd
    }

    /// The newest thread name for `id` in `session_index.jsonl`; empty
    /// when the index or the entry is absent. Latest entry wins.
    fn thread_name(&self, id: &str) -> String {
        if id.is_empty() {
            return String::new();
        }
        let Ok(text) = fs::read_to_string(self.home.join("session_index.jsonl")) else {
            return String::new();
        };
        let mut name = String::new();
        for line in text.lines() {
            let Ok(v) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if v.get("id").and_then(Value::as_str) == Some(id) {
                name = v
                    .get("thread_name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
            }
        }
        name
    }
}

impl Source for Codex {
    fn kind(&self) -> Kind {
        Kind::Codex
    }

    /// Lists `codex` processes sorted by PID (the app-server and
    /// mcp-server subcommands serve other clients and own no session
    /// pane of their own), each claiming the newest unclaimed rollout
    /// whose session_meta cwd matches the process's (see module docs).
    fn scan(&self) -> io::Result<Vec<Discovered>> {
        let candidates = self.rollouts(&self.sessions_root());
        let mut claimed: HashSet<PathBuf> = HashSet::new();
        let mut out = Vec::new();
        for p in procs(&self.proc_root)? {
            if p.args.first().map(|a| base(a)) != Some("codex") {
                continue;
            }
            if matches!(
                p.args.get(1).map(String::as_str),
                Some("app-server" | "mcp-server")
            ) {
                continue;
            }
            let path = candidates
                .iter()
                .find(|c| !claimed.contains(*c) && self.meta_cwd(c) == p.cwd)
                .map(|c| {
                    claimed.insert(c.clone());
                    c.to_string_lossy().into_owned()
                })
                .unwrap_or_default();
            out.push(Discovered {
                kind: Kind::Codex,
                pid: p.pid,
                cwd: p.cwd,
                path,
            });
        }
        Ok(out)
    }

    fn reader(&self, path: &str) -> Box<dyn TranscriptReader> {
        Box::new(Reader::new(path, CodexParser::default()))
    }

    fn earlier(&self, cwd: &str, current: &str) -> Vec<Earlier> {
        let mut files = self.rollouts(&self.sessions_root());
        files.extend(self.rollouts(&self.archived_root()));
        files.sort_by_key(|p| std::cmp::Reverse(modified(p)));
        let mut seen = HashSet::new();
        files
            .into_iter()
            .filter(|p| {
                let s = p.to_string_lossy();
                s != current && seen.insert(s.into_owned()) && self.meta_cwd(p) == cwd
            })
            .map(|p| Earlier {
                id: file_uuid(&p).chars().take(8).collect(),
                path: p.to_string_lossy().into_owned(),
                started: file_started(&p),
            })
            .collect()
    }

    /// Reads a rollout in full, folding the session-index thread name
    /// into the title when the rollout itself carries none.
    fn load(&self, path: &Path) -> io::Result<Session> {
        let mut r = self.reader(&path.to_string_lossy());
        let mut s = crate::transcript::load_with(path, &mut *r)?;
        if s.title.is_empty() {
            s.title = self.thread_name(&s.id);
        }
        Ok(s)
    }
}

fn modified(p: &Path) -> SystemTime {
    fs::metadata(p)
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// Collects `rollout-*.jsonl` files under `dir`, descending into the
/// `YYYY/MM/DD` layout (any depth is tolerated).
fn collect_rollouts(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            collect_rollouts(&p, out);
        } else if p.extension().is_some_and(|x| x == "jsonl")
            && p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("rollout-"))
        {
            out.push(p);
        }
    }
}

/// The `cwd` of the first line's `session_meta` payload; empty when the
/// file cannot be read or is not a rollout.
fn read_meta_cwd(path: &Path) -> String {
    let Ok(f) = fs::File::open(path) else {
        return String::new();
    };
    let mut line = String::new();
    if BufReader::new(f).read_line(&mut line).is_err() {
        return String::new();
    }
    let Ok(v) = serde_json::from_str::<Value>(&line) else {
        return String::new();
    };
    v.get("payload")
        .and_then(|p| p.get("cwd"))
        .or_else(|| v.get("cwd"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

/// The session UUID in a rollout file name
/// (`rollout-YYYY-MM-DDThh-mm-ss-<uuid>.jsonl`); the file stem's last
/// 36 characters when shaped right, else the stem.
fn file_uuid(p: &Path) -> String {
    let stem = p
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if stem.len() >= 36 {
        stem[stem.len() - 36..].to_string()
    } else {
        stem
    }
}

/// Session start parsed from a rollout file name's timestamp portion;
/// None when the name has no `YYYY-MM-DDThh-mm-ss` prefix after `rollout-`.
fn file_started(p: &Path) -> Option<DateTime<FixedOffset>> {
    let stem = p.file_stem()?.to_str()?;
    let ts = stem.strip_prefix("rollout-")?.get(..19)?;
    let naive = NaiveDateTime::parse_from_str(ts, "%Y-%m-%dT%H-%M-%S").ok()?;
    Some(Utc.from_utc_datetime(&naive).fixed_offset())
}

#[derive(Deserialize)]
struct Wire {
    #[serde(rename = "type", default)]
    kind: String,
    timestamp: Option<String>,
    payload: Option<Value>,
}

/// Parses Codex rollout lines. Stateful only in the previous cumulative
/// token total, so per-turn usage is the delta between successive
/// `token_count` snapshots.
#[derive(Default)]
struct CodexParser {
    prev_total: u64,
}

impl Parser for CodexParser {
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
        let Some(p) = &w.payload else { return };
        match w.kind.as_str() {
            "session_meta" => {
                let id = p
                    .get("id")
                    .or_else(|| p.get("session_id"))
                    .and_then(Value::as_str);
                if let Some(id) = id.filter(|s| !s.is_empty()) {
                    st.id = id.to_string();
                }
                if let Some(cwd) = p
                    .get("cwd")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    st.cwd = cwd.to_string();
                }
            }
            "turn_context" => {
                if let Some(cwd) = p
                    .get("cwd")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    st.cwd = cwd.to_string();
                }
                if let Some(model) = p
                    .get("model")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    st.model = model.to_string();
                }
            }
            "response_item" => self.response_item(p, st, out, ts),
            "event_msg" => self.event_msg(p, st),
            _ => {}
        }
    }
}

impl CodexParser {
    fn response_item(
        &mut self,
        p: &Value,
        st: &mut State,
        out: &mut Vec<Record>,
        ts: Option<DateTime<FixedOffset>>,
    ) {
        let Some(ty) = p.get("type").and_then(Value::as_str) else {
            return;
        };
        match ty {
            "message" => {
                let role = p.get("role").and_then(Value::as_str).unwrap_or("");
                if !matches!(role, "user" | "assistant") {
                    return;
                }
                let text = content_text(p.get("content"));
                let text = text.trim();
                // Injected context arrives as a user message; it is not
                // something the person said.
                if role == "user"
                    && (text.starts_with("<environment_context>")
                        || text.starts_with("<user_instructions>"))
                {
                    return;
                }
                st.last = crate::transcript::Turn {
                    role: role.to_string(),
                    tool_calls: false,
                };
                append_record(out, ts, role.to_string(), text.to_string());
            }
            _ if ty.ends_with("_call") => {
                // function_call, custom_tool_call, local_shell_call,
                // web_search_call, …: a tool-only turn, no chat text.
                st.last = crate::transcript::Turn {
                    role: "assistant".into(),
                    tool_calls: true,
                };
            }
            _ if ty.ends_with("_output") => {
                let text = output_text(p);
                st.last = crate::transcript::Turn {
                    role: "toolResult".into(),
                    tool_calls: false,
                };
                append_record(out, ts, "toolResult".into(), text);
            }
            // reasoning and anything else: not conversation.
            _ => {}
        }
    }

    fn event_msg(&mut self, p: &Value, st: &mut State) {
        let Some(ty) = p.get("type").and_then(Value::as_str) else {
            return;
        };
        match ty {
            "task_started" => {
                st.last = crate::transcript::Turn {
                    role: "user".into(),
                    tool_calls: false,
                };
            }
            "task_complete" | "turn_aborted" => {
                st.last = crate::transcript::Turn {
                    role: "assistant".into(),
                    tool_calls: false,
                };
            }
            "token_count" => self.token_count(p, st),
            // user_message/agent_message duplicate the response items.
            _ => {}
        }
    }

    /// Attributes the usage since the previous snapshot to the current
    /// model. `info.total_token_usage` is cumulative across the session;
    /// older builds inline the totals on the payload.
    fn token_count(&mut self, p: &Value, st: &mut State) {
        let info = p.get("info");
        let total = info
            .and_then(|i| i.get("total_token_usage"))
            .and_then(|u| u.get("total_tokens"))
            .and_then(Value::as_u64)
            .or_else(|| p.get("total_tokens").and_then(Value::as_u64));
        let last = info
            .and_then(|i| i.get("last_token_usage"))
            .and_then(|u| u.get("total_tokens"))
            .and_then(Value::as_u64);
        let delta = match total {
            Some(t) => {
                let d = t.saturating_sub(self.prev_total);
                self.prev_total = t;
                d
            }
            None => last.unwrap_or(0),
        };
        if st.model.is_empty() || (delta == 0 && last.is_none_or(|l| l == 0)) {
            return;
        }
        if delta > 0 {
            *st.model_tokens.entry(st.model.clone()).or_default() += delta;
        }
        *st.model_msgs.entry(st.model.clone()).or_default() += 1;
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

/// Joined text of a message content array (`input_text` / `output_text`
/// / `text` parts); a plain string passes through.
fn content_text(raw: Option<&Value>) -> String {
    match raw {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter(|p| {
                matches!(
                    p.get("type").and_then(Value::as_str),
                    Some("input_text" | "output_text" | "text")
                )
            })
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// A tool call's output: the `output` string, or the joined text of an
/// array-shaped output.
fn output_text(p: &Value) -> String {
    match p.get("output") {
        Some(Value::String(s)) => s.clone(),
        Some(v) => content_text(Some(v)),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::fs::symlink;

    fn source(root: &Path) -> Codex {
        Codex::new(root.join("proc"), root)
    }

    fn line(f: &mut fs::File, s: &str) {
        writeln!(f, "{s}").unwrap();
    }

    fn rollout(root: &Path, rel: &str, cwd: &str) -> PathBuf {
        let p = root.join("sessions").join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        let mut f = fs::File::create(&p).unwrap();
        line(
            &mut f,
            &format!(
                r#"{{"timestamp":"2026-12-24T00:00:00Z","type":"session_meta","payload":{{"id":"u1","cwd":"{cwd}"}}}}"#
            ),
        );
        p
    }

    #[test]
    fn parser_keeps_conversation_tools_and_token_deltas() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("r.jsonl");
        let mut f = fs::File::create(&path).unwrap();
        line(
            &mut f,
            r#"{"timestamp":"2026-12-24T00:00:00Z","type":"session_meta","payload":{"id":"u1","cwd":"/app/x"}}"#,
        );
        // Injected context and system/developer messages never surface.
        line(
            &mut f,
            r#"{"timestamp":"2026-12-24T00:00:30Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<environment_context><cwd>/app/x</cwd></environment_context>"}]}}"#,
        );
        line(
            &mut f,
            r#"{"timestamp":"2026-12-24T00:00:40Z","type":"response_item","payload":{"type":"message","role":"developer","content":[{"type":"input_text","text":"permissions"}]}}"#,
        );
        line(
            &mut f,
            r#"{"timestamp":"2026-12-24T00:01:00Z","type":"turn_context","payload":{"cwd":"/app/x","model":"gpt-x"}}"#,
        );
        line(
            &mut f,
            r#"{"timestamp":"2026-12-24T00:01:00Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"hi"}]}}"#,
        );
        // The event_msg duplicate of the prompt is not shown twice.
        line(
            &mut f,
            r#"{"timestamp":"2026-12-24T00:01:01Z","type":"event_msg","payload":{"type":"user_message","message":"hi"}}"#,
        );
        line(
            &mut f,
            r#"{"timestamp":"2026-12-24T00:02:00Z","type":"response_item","payload":{"type":"reasoning","summary":[]}}"#,
        );
        line(
            &mut f,
            r#"{"timestamp":"2026-12-24T00:02:10Z","type":"response_item","payload":{"type":"function_call","name":"shell","arguments":"{}"}}"#,
        );
        line(
            &mut f,
            r#"{"timestamp":"2026-12-24T00:02:20Z","type":"response_item","payload":{"type":"function_call_output","output":"file body"}}"#,
        );
        line(
            &mut f,
            r#"{"timestamp":"2026-12-24T00:02:30Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":10,"output_tokens":5,"total_tokens":15},"last_token_usage":{"total_tokens":15}}}}"#,
        );
        line(
            &mut f,
            r#"{"timestamp":"2026-12-24T00:03:00Z","type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"hello"}]}}"#,
        );
        line(
            &mut f,
            r#"{"timestamp":"2026-12-24T00:03:10Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":10,"output_tokens":5,"total_tokens":40},"last_token_usage":{"total_tokens":25}}}}"#,
        );
        line(
            &mut f,
            r#"{"timestamp":"2026-12-24T00:03:20Z","type":"event_msg","payload":{"type":"task_complete"}}"#,
        );
        drop(f);

        let s = source(dir.path()).load(&path).unwrap();
        assert_eq!(s.id, "u1");
        assert_eq!(s.cwd, "/app/x");
        assert_eq!(s.model, "gpt-x");
        // Cumulative snapshots are attributed by delta, not re-summed.
        assert_eq!(s.model_tokens["gpt-x"], 40);
        assert_eq!(s.model_msgs["gpt-x"], 2);
        let texts: Vec<(&str, &str)> = s
            .records
            .iter()
            .map(|r| (r.role.as_str(), r.text.as_str()))
            .collect();
        assert_eq!(
            texts,
            [
                ("user", "hi"),
                ("toolResult", "file body"),
                ("assistant", "hello")
            ]
        );
        assert_eq!(s.last.role, "assistant");
        assert!(!s.last.tool_calls);
        // label_of falls back to the first real user message.
        assert_eq!(crate::transcript::label_of(&s), "hi");
    }

    #[test]
    fn parser_tool_call_without_output_is_working() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("r.jsonl");
        let mut f = fs::File::create(&path).unwrap();
        line(
            &mut f,
            r#"{"timestamp":"2026-12-24T00:01:00Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"hi"}]}}"#,
        );
        line(
            &mut f,
            r#"{"timestamp":"2026-12-24T00:02:00Z","type":"response_item","payload":{"type":"custom_tool_call","name":"apply_patch","input":"x"}}"#,
        );
        drop(f);
        let s = source(dir.path()).load(&path).unwrap();
        assert_eq!(s.last.role, "assistant");
        assert!(s.last.tool_calls);
        assert_eq!(s.records.len(), 1);
    }

    fn fake_codex(root: &Path, pid: u32, args: &[&str], cwd: &str) {
        let dir = root.join(pid.to_string());
        fs::create_dir_all(&dir).unwrap();
        let mut cmdline = args.join("\0");
        cmdline.push('\0');
        fs::write(dir.join("cmdline"), cmdline).unwrap();
        symlink(cwd, dir.join("cwd")).unwrap();
    }

    #[test]
    fn scan_claims_newest_rollout_with_matching_cwd() {
        let dir = tempfile::tempdir().unwrap();
        rollout(
            dir.path(),
            "2026/12/24/rollout-2026-12-24T01-00-00-11111111-1111-1111-1111-111111111111.jsonl",
            "/app/other",
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        let mine = rollout(
            dir.path(),
            "2026/12/24/rollout-2026-12-24T02-00-00-22222222-2222-2222-2222-222222222222.jsonl",
            "/app/x",
        );
        let proc_root = dir.path().join("proc");
        fake_codex(&proc_root, 100, &["codex"], "/app/x");
        fake_codex(&proc_root, 200, &["codex", "app-server"], "/app/x");
        fake_codex(&proc_root, 300, &["codex"], "/app/nowhere");

        let got = source(dir.path()).scan().unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].kind, Kind::Codex);
        assert_eq!(got[0].path, mine.to_string_lossy());
        assert_eq!(got[1].path, "");
    }

    #[test]
    fn earlier_lists_worktree_rollouts_newest_first_with_parsed_starts() {
        let dir = tempfile::tempdir().unwrap();
        let a = rollout(
            dir.path(),
            "2026/12/23/rollout-2026-12-23T01-00-00-aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa.jsonl",
            "/app/x",
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
        let b = rollout(
            dir.path(),
            "2026/12/24/rollout-2026-12-24T02-00-00-bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb.jsonl",
            "/app/x",
        );
        rollout(
            dir.path(),
            "2026/12/24/rollout-2026-12-24T03-00-00-cccccccc-cccc-cccc-cccc-cccccccccccc.jsonl",
            "/app/other",
        );

        let got = source(dir.path()).earlier("/app/x", &b.to_string_lossy());
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].path, a.to_string_lossy());
        assert_eq!(got[0].id, "aaaaaaaa");
        assert_eq!(
            got[0].started.map(|t| t.to_rfc3339()),
            Some("2026-12-23T01:00:00+00:00".into())
        );
        assert!(source(dir.path()).earlier("/app/missing", "").is_empty());
    }

    #[test]
    fn load_folds_session_index_title() {
        let dir = tempfile::tempdir().unwrap();
        let p = rollout(
            dir.path(),
            "2026/12/24/rollout-2026-12-24T02-00-00-u1.jsonl",
            "/app/x",
        );
        // rollout() writes id "u1"; the index names it, newest entry wins.
        fs::write(
            dir.path().join("session_index.jsonl"),
            "{\"id\":\"u1\",\"thread_name\":\"Old\",\"updated_at\":\"2026-12-24T00:00:00Z\"}\n\
             {\"id\":\"other\",\"thread_name\":\"Nope\",\"updated_at\":\"2026-12-24T00:00:00Z\"}\n\
             {\"id\":\"u1\",\"thread_name\":\"Fix the bug\",\"updated_at\":\"2026-12-24T01:00:00Z\"}\n",
        )
        .unwrap();
        let s = source(dir.path()).load(&p).unwrap();
        assert_eq!(s.title, "Fix the bug");
        assert_eq!(crate::transcript::label_of(&s), "Fix the bug");
    }
}
