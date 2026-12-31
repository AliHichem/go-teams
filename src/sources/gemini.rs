//! The Gemini CLI source: running `gemini` processes and their chat
//! transcripts under `<gemini-home>/tmp/<project>/chats/`.
//!
//! The home is `$GEMINI_CLI_HOME` or `~/.gemini`. A project directory is
//! named from the cwd's basename (deduplicated by Gemini itself) and
//! carries a `.project_root` file holding the cwd, so a process is bound
//! to chats by matching that file (falling back to `projects.json`) —
//! never by guessing the name. Binding is otherwise the same heuristic
//! as Claude's (verified against Gemini CLI 0.74.0, 2026-12-27): there
//! is no pid→session registry, so a scan claims, per process in pid
//! order, the newest unclaimed chat file in its project. Gemini creates
//! the chat file at launch, so a fresh process usually claims its own
//! file at once; two Gemini sessions in one project can still swap
//! chats between polls as writes alternate.
//!
//! Two on-disk formats exist and both are read: the current `.jsonl`
//! (a patch log: header line, `$set` metadata/snapshots, plain message
//! records upserted by id, `$patch` edits, `$rewindTo` truncations) and
//! the legacy `.json` (one whole document, rewritten per message). The
//! reader therefore folds the whole file into the final message list on
//! every change and diffs it against what it has emitted, instead of
//! tailing lines: upserts and rewrites then need no special cases, and
//! a divergent rewrite is reported as a restart. Subagents are separate
//! chat files under `chats/<parent-session-id>/`, linked back to the
//! parent file by session id. Read-only.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, FixedOffset};
use serde_json::Value;

use crate::source::{base, procs, Discovered, Kind, Source};
use crate::transcript::{Earlier, Record, State, TranscriptReader, Turn};

/// The Gemini source, configured with the directories it reads.
pub struct Gemini {
    /// Process table root (normally `/proc`).
    proc_root: PathBuf,
    /// Gemini's home (`$GEMINI_CLI_HOME` or `~/.gemini`): project chats
    /// live under `tmp/`, the cwd→name registry is `projects.json`.
    home: PathBuf,
}

impl Gemini {
    pub fn new(proc_root: impl Into<PathBuf>, home: impl Into<PathBuf>) -> Self {
        Gemini {
            proc_root: proc_root.into(),
            home: home.into(),
        }
    }

    fn tmp_root(&self) -> PathBuf {
        self.home.join("tmp")
    }
}

impl Source for Gemini {
    fn kind(&self) -> Kind {
        Kind::Gemini
    }

    /// Lists `gemini` processes sorted by PID, each claiming the newest
    /// unclaimed chat in its project (see module docs). A process with
    /// no candidate gets an empty path. Installed launches are a shim
    /// chain (a waiting parent `node` and its child running the bundle),
    /// so a process whose parent is also Gemini is dropped — one agent
    /// per chain, whichever link readlink resolution matched.
    fn scan(&self) -> io::Result<Vec<Discovered>> {
        let found: Vec<_> = procs(&self.proc_root)?
            .into_iter()
            .filter(|p| is_gemini(&p.args))
            .collect();
        let pids: HashSet<u32> = found.iter().map(|p| p.pid).collect();
        let mut claimed: HashSet<PathBuf> = HashSet::new();
        let mut out = Vec::new();
        for p in found {
            if ppid(&p.dir).is_some_and(|pp| pids.contains(&pp)) {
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
                kind: Kind::Gemini,
                pid: p.pid,
                cwd: p.cwd,
                path,
            });
        }
        Ok(out)
    }

    fn reader(&self, path: &str) -> Box<dyn TranscriptReader> {
        Box::new(GeminiReader::new(path))
    }

    fn earlier(&self, cwd: &str, current: &str) -> Vec<Earlier> {
        self.candidates(cwd)
            .into_iter()
            .filter(|p| p.to_string_lossy() != current)
            .map(|p| Earlier {
                id: short_id(&p),
                path: p.to_string_lossy().into_owned(),
                started: file_started(&p),
            })
            .collect()
    }

    /// Subagent chats of each parent: the files under
    /// `chats/<parent-session-id>/` beside the parent chat. The parent's
    /// full session id comes from its header (the file name carries only
    /// its first eight characters).
    fn subagent_paths(&self, parents: &[String]) -> HashMap<String, Vec<String>> {
        let mut out = HashMap::new();
        for parent in parents {
            let Some(id) = header_session_id(Path::new(parent)) else {
                continue;
            };
            let Some(dir) = Path::new(parent).parent() else {
                continue;
            };
            let mut subs: Vec<String> = chat_files(&dir.join(&id))
                .into_iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            subs.sort();
            if !subs.is_empty() {
                out.insert(parent.clone(), subs);
            }
        }
        out
    }
}

impl Gemini {
    /// Chat files for `cwd`, newest first by mtime.
    fn candidates(&self, cwd: &str) -> Vec<PathBuf> {
        let mut files: Vec<PathBuf> = Vec::new();
        for dir in self.project_dirs(cwd) {
            files.extend(chat_files(&dir.join("chats")));
        }
        files.sort_by(|a, b| modified(b).cmp(&modified(a)).then_with(|| a.cmp(b)));
        files.dedup();
        files
    }

    /// Project temp directories whose `.project_root` names `cwd`, plus
    /// the directory `projects.json` registers for it. Sorted for
    /// determinism; missing directories are tolerated by callers.
    fn project_dirs(&self, cwd: &str) -> Vec<PathBuf> {
        let root = self.tmp_root();
        let mut out: Vec<PathBuf> = Vec::new();
        if let Ok(rd) = fs::read_dir(&root) {
            for e in rd.flatten() {
                let dir = e.path();
                if !dir.is_dir() {
                    continue;
                }
                if let Ok(root_cwd) = fs::read_to_string(dir.join(".project_root")) {
                    if root_cwd.trim() == cwd {
                        out.push(dir);
                    }
                }
            }
        }
        if let Ok(raw) = fs::read(self.home.join("projects.json")) {
            if let Ok(v) = serde_json::from_slice::<Value>(&raw) {
                if let Some(name) = v
                    .get("projects")
                    .and_then(|p| p.get(cwd))
                    .and_then(Value::as_str)
                {
                    out.push(root.join(name));
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }
}

/// Whether an argv is a Gemini CLI process. Installed launches run as
/// `node …/@google/gemini-cli/bundle/gemini.js` or through a `bin/gemini`
/// shim that re-execs node, native/shim launches as plain `gemini`, so
/// all shapes count — but a similarly named project script does not:
/// non-plain argv0s must resolve (textually or through symlinks) into a
/// `gemini-cli` path segment.
fn is_gemini(args: &[String]) -> bool {
    let Some(a0) = args.first() else { return false };
    if matches!(base(a0), "gemini" | "gemini.js") {
        return true;
    }
    args.iter().any(|a| {
        matches!(base(a), "gemini" | "gemini.js")
            && (a.split('/').any(|seg| seg == "gemini-cli")
                || fs::canonicalize(a)
                    .is_ok_and(|p| p.components().any(|c| c.as_os_str() == "gemini-cli")))
    })
}

/// Parent pid from a `/proc/<pid>/stat`, whose comm field may contain
/// spaces or parens — fields resume after the last `)`.
fn ppid(dir: &Path) -> Option<u32> {
    let stat = fs::read_to_string(dir.join("stat")).ok()?;
    let rest = stat.rsplit(')').next()?;
    rest.split_whitespace().nth(1)?.parse().ok()
}

fn modified(p: &Path) -> SystemTime {
    fs::metadata(p)
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// Chat files directly in `dir` (subagent subdirectories excluded),
/// unsorted.
fn chat_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    rd.flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && matches!(
                    p.extension().and_then(|x| x.to_str()),
                    Some("json") | Some("jsonl")
                )
        })
        .collect()
}

/// The session id a chat file's header names, read from its first bytes.
/// Both formats put `sessionId` first; a prefix scan avoids parsing a
/// whole legacy document just for the id.
fn header_session_id(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut buf = vec![0u8; 64 * 1024];
    let n = fs::File::open(path).ok()?.read(&mut buf).ok()?;
    buf.truncate(n);
    extract_session_id(&buf)
}

fn extract_session_id(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    let at = text.find("\"sessionId\"")?;
    let rest = text[at + "\"sessionId\"".len()..].split(':').nth(1)?;
    let rest = rest.trim_start().trim_start_matches('"');
    let end = rest.find('"')?;
    let id = &rest[..end];
    (!id.is_empty()).then(|| id.to_string())
}

/// Short session id from a chat file name: `session-<ts>-<8 hex>.jsonl`
/// carries it last; anything else falls back to the stem's first eight
/// characters.
fn short_id(p: &Path) -> String {
    let stem = p
        .file_stem()
        .map(|x| x.to_string_lossy().into_owned())
        .unwrap_or_default();
    let last = stem.rsplit('-').next().unwrap_or(&stem);
    if stem.starts_with("session-") && last.len() == 8 {
        last.to_string()
    } else {
        stem.chars().take(8).collect()
    }
}

/// Start time from a chat file name (`session-2026-03-12T11-29-<id>` is
/// the ISO start with `:` flattened, in UTC). None for other names.
fn file_started(p: &Path) -> Option<DateTime<FixedOffset>> {
    let stem = p.file_stem()?.to_str()?;
    let ts = stem.strip_prefix("session-")?.get(..16)?;
    let (date, time) = ts.split_once('T')?;
    DateTime::parse_from_rfc3339(&format!("{date}T{}:00Z", time.replace('-', ":"))).ok()
}

/// One chat file, folded whole on every change (see module docs). The
/// file stamp (size + mtime) skips re-reads of unchanged files; a parse
/// failure (a write in flight) keeps the previous state and is retried
/// on the next poll.
struct GeminiReader {
    path: PathBuf,
    st: State,
    emitted: Vec<Record>,
    restarted: bool,
    stamp: Option<(u64, Option<SystemTime>)>,
}

impl GeminiReader {
    fn new(path: impl Into<PathBuf>) -> Self {
        GeminiReader {
            path: path.into(),
            st: State::default(),
            emitted: Vec::new(),
            restarted: false,
            stamp: None,
        }
    }
}

impl TranscriptReader for GeminiReader {
    fn read_new(&mut self) -> io::Result<Vec<Record>> {
        self.restarted = false;
        let meta = match fs::metadata(&self.path) {
            Ok(m) => m,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let stamp = (meta.len(), meta.modified().ok());
        if self.stamp == Some(stamp) {
            return Ok(Vec::new());
        }
        let bytes = fs::read(&self.path)?;
        let Some((header, messages)) = parse_chat(&bytes, &self.path) else {
            // Mid-write: keep the old state; the stamp moves again when
            // the write completes, so the next poll retries.
            return Ok(Vec::new());
        };
        self.stamp = Some(stamp);
        let (mut st, records) = fold(&header, &messages, &self.path);
        st.modified = meta.modified().ok();
        self.st = st;
        if records == self.emitted {
            return Ok(Vec::new());
        }
        let delta = if records.len() >= self.emitted.len()
            && records[..self.emitted.len()] == self.emitted[..]
        {
            records[self.emitted.len()..].to_vec()
        } else {
            self.restarted = true;
            records.clone()
        };
        self.emitted = records;
        Ok(delta)
    }

    fn restarted(&self) -> bool {
        self.restarted
    }

    fn state(&self) -> &State {
        &self.st
    }
}

/// Parses one chat file into its header object and final message list.
/// `.jsonl` is folded line by line (`$set` snapshots replace the list,
/// plain records upsert by id, `$patch` edits, `$rewindTo` truncates);
/// `.json` is a single document whose `messages` are the list. None
/// when nothing parses yet.
fn parse_chat(bytes: &[u8], path: &Path) -> Option<(Value, Vec<Value>)> {
    if path.extension().is_some_and(|x| x == "json") {
        let doc: Value = serde_json::from_slice(bytes).ok()?;
        let messages = doc.get("messages").and_then(Value::as_array).cloned()?;
        return Some((doc, messages));
    }
    let mut header = Value::Object(Default::default());
    let mut messages: Vec<Value> = Vec::new();
    let mut any = false;
    for line in bytes.split(|b| *b == b'\n') {
        if line.iter().all(|b| b.is_ascii_whitespace()) {
            continue;
        }
        let Ok(rec) = serde_json::from_slice::<Value>(line) else {
            continue;
        };
        any = true;
        if let Some(id) = rec.get("$rewindTo").and_then(Value::as_str) {
            match messages
                .iter()
                .position(|m| m.get("id").and_then(Value::as_str) == Some(id))
            {
                Some(at) => messages.truncate(at),
                None => messages.clear(),
            }
        } else if let Some(patch) = rec.get("$patch") {
            apply_patch(&mut messages, patch);
        } else if let Some(set) = rec.get("$set") {
            if let Some(list) = set.get("messages").and_then(Value::as_array) {
                messages.clear();
                for m in list {
                    upsert(&mut messages, m.clone());
                }
            }
            merge(&mut header, set);
        } else if rec.get("sessionId").is_some() && rec.get("projectHash").is_some() {
            merge(&mut header, &rec);
            if let Some(list) = rec.get("messages").and_then(Value::as_array) {
                for m in list {
                    upsert(&mut messages, m.clone());
                }
            }
        } else if rec.get("id").is_some() {
            upsert(&mut messages, rec);
        }
    }
    any.then(|| (header, messages))
}

fn merge(dst: &mut Value, src: &Value) {
    if let (Some(d), Some(s)) = (dst.as_object_mut(), src.as_object()) {
        for (k2, v) in s {
            d.insert(k2.clone(), v.clone());
        }
    }
}

fn upsert(messages: &mut Vec<Value>, msg: Value) {
    let id = msg.get("id").and_then(Value::as_str).map(str::to_string);
    if let Some(id) = &id {
        if let Some(at) = messages
            .iter()
            .position(|m| m.get("id").and_then(Value::as_str) == Some(id.as_str()))
        {
            messages[at] = msg;
            return;
        }
    }
    messages.push(msg);
}

/// Applies one `$patch` object: content/tool-call edits by id, removals,
/// and reorderings. Edits to unknown ids are dropped, as Gemini's own
/// reader does.
fn apply_patch(messages: &mut Vec<Value>, patch: &Value) {
    let mut targets: Vec<&Value> = Vec::new();
    if patch.get("id").is_some() {
        targets.push(patch);
    }
    if let Some(updates) = patch.get("updates").and_then(Value::as_array) {
        targets.extend(updates.iter());
    }
    for t in targets {
        let Some(id) = t.get("id").and_then(Value::as_str) else {
            continue;
        };
        let Some(m) = messages
            .iter_mut()
            .find(|m| m.get("id").and_then(Value::as_str) == Some(id))
        else {
            continue;
        };
        if let Some(content) = t.get("content") {
            m["content"] = content.clone();
        }
        if let Some(calls) = t.get("toolCalls").and_then(Value::as_array) {
            if m.get("toolCalls").is_none() && !calls.is_empty() {
                m["toolCalls"] = Value::Array(calls.clone());
            }
        }
    }
    if let Some(remove) = patch.get("removeIds").and_then(Value::as_array) {
        for id in remove.iter().filter_map(Value::as_str) {
            messages.retain(|m| m.get("id").and_then(Value::as_str) != Some(id));
        }
    }
    if let Some(order) = patch.get("orderIds").and_then(Value::as_array) {
        let ids: Vec<String> = order
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        messages.sort_by_key(|m| {
            let id = m.get("id").and_then(Value::as_str).unwrap_or_default();
            ids.iter().position(|o| o == id).unwrap_or(usize::MAX)
        });
    }
}

/// The normalized state and conversation for a reconstructed message
/// list. Synthetic user turns (`<session_context>` setup) and
/// info/error records produce neither records nor a last turn.
fn fold(header: &Value, messages: &[Value], path: &Path) -> (State, Vec<Record>) {
    let mut st = State::default();
    if let Some(id) = header.get("sessionId").and_then(Value::as_str) {
        st.id = id.to_string();
    }
    if let Some(t) = header.get("startTime").and_then(Value::as_str) {
        st.started = DateTime::parse_from_rfc3339(t).ok();
    }
    if header.get("kind").and_then(Value::as_str) == Some("subagent") {
        st.parent_session = parent_chat_path(path);
    }
    let mut records = Vec::new();
    for m in messages {
        let ts = m
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(|s| DateTime::parse_from_rfc3339(s).ok());
        match m.get("type").and_then(Value::as_str) {
            Some("user") => {
                let (text, tool_result) = user_body(m.get("content"));
                if !tool_result && is_synthetic_user(&text) {
                    continue;
                }
                let role = if tool_result { "toolResult" } else { "user" };
                st.last = Turn {
                    role: role.to_string(),
                    tool_calls: false,
                };
                push_record(&mut records, ts, role, text);
            }
            Some("gemini") => {
                let text = message_text(m.get("content"));
                let tool_calls = m
                    .get("toolCalls")
                    .and_then(Value::as_array)
                    .is_some_and(|c| !c.is_empty());
                if let Some(model) = m.get("model").and_then(Value::as_str) {
                    if !model.is_empty() {
                        st.model = model.to_string();
                        *st.model_msgs.entry(model.to_string()).or_default() += 1;
                        let tokens = token_total(m.get("tokens"));
                        if tokens > 0 {
                            *st.model_tokens.entry(model.to_string()).or_default() += tokens;
                        }
                    }
                }
                st.last = Turn {
                    role: "assistant".to_string(),
                    tool_calls,
                };
                push_record(&mut records, ts, "assistant", text);
            }
            _ => {}
        }
    }
    (st, records)
}

fn push_record(
    records: &mut Vec<Record>,
    time: Option<DateTime<FixedOffset>>,
    role: &str,
    text: String,
) {
    if !text.trim().is_empty() {
        records.push(Record {
            time,
            role: role.to_string(),
            text,
        });
    }
}

/// The parent chat of a subagent transcript at
/// `chats/<parent-id>/<file>`: the top-level chat whose short id (its
/// file name's last segment) matches the parent id's first eight
/// characters. Empty when no such file exists.
fn parent_chat_path(path: &Path) -> String {
    let Some(parent_dir) = path.parent() else {
        return String::new();
    };
    let Some(parent_id) = parent_dir.file_name().and_then(|x| x.to_str()) else {
        return String::new();
    };
    let Some(chats) = parent_dir.parent() else {
        return String::new();
    };
    let short = &parent_id[..parent_id.len().min(8)];
    chat_files(chats)
        .into_iter()
        .find(|p| short_id(p) == short)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Gemini's injected setup turns, never written by the person: the
/// session-context prompt and hook context.
fn is_synthetic_user(text: &str) -> bool {
    let t = text.trim();
    t.is_empty() || t.starts_with("<session_context>") || t.starts_with("<hook_context>")
}

/// A user message's text and whether it is a tool result. Content is a
/// string or parts: `text` parts join, `functionResponse` parts
/// contribute their `response.output` (falling back to any string
/// field) and mark the turn a tool result.
fn user_body(raw: Option<&Value>) -> (String, bool) {
    match raw {
        Some(Value::String(s)) => (s.clone(), false),
        Some(Value::Array(parts)) => {
            let mut text = String::new();
            let mut tool_result = false;
            for p in parts {
                if let Some(t) = p.get("text").and_then(Value::as_str) {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(t);
                } else if let Some(fr) = p.get("functionResponse") {
                    tool_result = true;
                    let out = fr
                        .get("response")
                        .and_then(|r| r.get("output"))
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    if !out.is_empty() {
                        if !text.is_empty() {
                            text.push('\n');
                        }
                        text.push_str(out);
                    }
                }
            }
            (text, tool_result)
        }
        _ => (String::new(), false),
    }
}

/// An assistant message's text: the content string, or its `text` parts
/// joined. Thoughts and tool calls are not conversation text.
fn message_text(raw: Option<&Value>) -> String {
    match raw {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

fn token_total(raw: Option<&Value>) -> u64 {
    let Some(t) = raw else { return 0 };
    if let Some(total) = t.get("total").and_then(Value::as_u64) {
        return total;
    }
    ["input", "output", "cached", "thoughts", "tool"]
        .iter()
        .filter_map(|k| t.get(*k).and_then(Value::as_u64))
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::fs::symlink;

    fn source(root: &Path) -> Gemini {
        Gemini::new(root.join("proc"), root)
    }

    fn line(f: &mut fs::File, s: &str) {
        writeln!(f, "{s}").unwrap();
    }

    fn chat(root: &Path, project: &str, name: &str) -> PathBuf {
        let dir = root.join("tmp").join(project).join("chats");
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join(name);
        fs::write(&p, "{}\n").unwrap();
        p
    }

    fn project(root: &Path, name: &str, cwd: &str) -> PathBuf {
        let dir = root.join("tmp").join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(".project_root"), cwd).unwrap();
        dir.join("chats")
    }

    const HEADER: &str = r#"{"sessionId":"18773b34-b99c-44a7-af47-38461735579b","projectHash":"abc","startTime":"2026-12-27T08:59:28.108Z","lastUpdated":"2026-12-27T08:59:28.108Z","kind":"main"}"#;

    #[test]
    fn jsonl_fold_skips_synthetic_and_counts_upserts_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session-2026-12-27T08-59-18773b34.jsonl");
        let mut f = fs::File::create(&path).unwrap();
        line(&mut f, HEADER);
        line(
            &mut f,
            r#"{"$set":{"messages":[{"id":"m0","timestamp":"2026-12-27T08:59:28.108Z","type":"user","content":[{"text":"<session_context>\nsetup</session_context>"}]}]}}"#,
        );
        line(
            &mut f,
            r#"{"id":"m1","timestamp":"2026-12-27T08:59:30Z","type":"info","content":"Update successful!"}"#,
        );
        line(
            &mut f,
            r#"{"id":"m2","timestamp":"2026-12-27T08:59:31Z","type":"user","content":[{"text":"hi"}]}"#,
        );
        // First form of the assistant turn: no text yet, no tool calls.
        line(
            &mut f,
            r#"{"id":"m3","timestamp":"2026-12-27T08:59:32Z","type":"gemini","content":"","thoughts":[],"tokens":{"input":10,"output":5,"cached":2,"thoughts":0,"tool":0,"total":17},"model":"gemini-x"}"#,
        );
        // Upsert of the same id adds the tool call and repeats the tokens.
        line(
            &mut f,
            r#"{"id":"m3","timestamp":"2026-12-27T08:59:32Z","type":"gemini","content":"","thoughts":[],"tokens":{"input":10,"output":5,"cached":2,"thoughts":0,"tool":0,"total":17},"model":"gemini-x","toolCalls":[{"id":"c1","name":"read_file"}]}"#,
        );
        line(
            &mut f,
            r#"{"id":"m4","timestamp":"2026-12-27T08:59:33Z","type":"user","content":[{"functionResponse":{"id":"c1","name":"read_file","response":{"output":"file body"}}}]}"#,
        );
        line(
            &mut f,
            r#"{"id":"m5","timestamp":"2026-12-27T08:59:40Z","type":"gemini","content":"done","thoughts":[],"tokens":{"total":3},"model":"gemini-x"}"#,
        );
        drop(f);

        let s = source(dir.path()).load(&path).unwrap();
        assert_eq!(s.id, "18773b34-b99c-44a7-af47-38461735579b");
        assert_eq!(s.model, "gemini-x");
        assert_eq!(s.model_tokens["gemini-x"], 20);
        assert_eq!(s.model_msgs["gemini-x"], 2);
        let got: Vec<(&str, &str)> = s
            .records
            .iter()
            .map(|r| (r.role.as_str(), r.text.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("user", "hi"),
                ("toolResult", "file body"),
                ("assistant", "done")
            ]
        );
        assert_eq!(s.last.role, "assistant");
        assert!(!s.last.tool_calls);
        assert!(s.started.is_some());
    }

    #[test]
    fn reader_reports_new_appends_and_restarts_on_rewrite() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s.jsonl");
        fs::write(&path, format!("{HEADER}\n{{\"id\":\"m1\",\"type\":\"user\",\"content\":[{{\"text\":\"one\"}}]}}\n")).unwrap();
        let mut r = source(dir.path()).reader(path.to_str().unwrap());
        assert_eq!(r.read_new().unwrap().len(), 1);
        assert!(!r.restarted());
        assert!(r.read_new().unwrap().is_empty());

        // An upsert changing emitted text is a restart with the full list.
        let mut f = fs::OpenOptions::new().append(true).open(&path).unwrap();
        line(
            &mut f,
            r#"{"id":"m1","type":"user","content":[{"text":"one edited"}]}"#,
        );
        line(
            &mut f,
            r#"{"id":"m2","type":"gemini","content":"reply","model":"gemini-x"}"#,
        );
        drop(f);
        let delta = r.read_new().unwrap();
        assert!(r.restarted());
        assert_eq!(delta.len(), 2);
        assert_eq!(delta[0].text, "one edited");

        // A $rewindTo truncating the list restarts too.
        let mut f = fs::OpenOptions::new().append(true).open(&path).unwrap();
        line(&mut f, r#"{"$rewindTo":"m2"}"#);
        drop(f);
        let delta = r.read_new().unwrap();
        assert!(r.restarted());
        assert_eq!(delta.len(), 1);
    }

    #[test]
    fn legacy_json_document_loads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session-x-12345678.json");
        fs::write(
            &path,
            r#"{"sessionId":"aaaaaaaa-bbbb-cccc","startTime":"2026-03-12T19:40:20.429Z","kind":"main","messages":[{"id":"a","timestamp":"2026-03-12T19:40:20.429Z","type":"info","content":"Request cancelled."},{"id":"b","timestamp":"2026-03-12T19:40:21Z","type":"user","content":[{"text":"config path"}]},{"id":"c","timestamp":"2026-03-12T19:40:22Z","type":"gemini","content":"in ~/.gemini","model":"gemini-y","tokens":{"input":4,"output":6,"total":10}}]}"#,
        )
        .unwrap();
        let s = source(dir.path()).load(&path).unwrap();
        assert_eq!(s.id, "aaaaaaaa-bbbb-cccc");
        assert_eq!(s.model_tokens["gemini-y"], 10);
        let texts: Vec<&str> = s.records.iter().map(|r| r.text.as_str()).collect();
        assert_eq!(texts, ["config path", "in ~/.gemini"]);
    }

    fn fake_gemini(root: &Path, pid: u32, cwd: &str, cmdline: &[u8]) {
        let dir = root.join(pid.to_string());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("cmdline"), cmdline).unwrap();
        symlink(cwd, dir.join("cwd")).unwrap();
    }

    #[test]
    fn scan_claims_newest_unclaimed_chat_per_project() {
        let dir = tempfile::tempdir().unwrap();
        project(dir.path(), "x", "/app/x");
        let old = chat(dir.path(), "x", "session-2026-12-27T08-00-11111111.jsonl");
        std::thread::sleep(std::time::Duration::from_millis(5));
        let new = chat(dir.path(), "x", "session-2026-12-27T09-00-22222222.jsonl");
        // A subagent chat beside them is not a top-level candidate.
        let subdir = dir
            .path()
            .join("tmp/x/chats/aaaaaaaa-0000-0000-0000-000000000000");
        fs::create_dir_all(&subdir).unwrap();
        fs::write(subdir.join("sub.jsonl"), "{}\n").unwrap();

        let proc = dir.path().join("proc");
        fake_gemini(
            &proc,
            100,
            "/app/x",
            b"node\0/home/u/@google/gemini-cli/bundle/gemini.js\0",
        );
        fake_gemini(&proc, 200, "/app/x", b"gemini\0");
        fake_gemini(&proc, 300, "/app/nowhere", b"gemini\0");
        fake_gemini(&proc, 400, "/app/x", b"unrelated\0");

        let got = source(dir.path()).scan().unwrap();
        assert_eq!(got.len(), 3);
        assert_eq!(got[0].kind, Kind::Gemini);
        assert_eq!(got[0].path, new.to_string_lossy());
        assert_eq!(got[1].path, old.to_string_lossy());
        assert_eq!(got[2].path, "");
    }

    #[test]
    fn scan_drops_shim_child_of_a_gemini_parent() {
        let dir = tempfile::tempdir().unwrap();
        project(dir.path(), "x", "/app/x");
        chat(dir.path(), "x", "session-2026-12-27T09-00-22222222.jsonl");
        let proc = dir.path().join("proc");
        fake_gemini(
            &proc,
            100,
            "/app/x",
            b"node\0/home/u/@google/gemini-cli/bundle/gemini.js\0",
        );
        fake_gemini(
            &proc,
            101,
            "/app/x",
            b"node\0--max-old-space-size=15968\0/home/u/@google/gemini-cli/bundle/gemini.js\0",
        );
        fs::write(
            proc.join("101/stat"),
            "101 (node) S 100 101 101 0 -1 4194304",
        )
        .unwrap();

        let got = source(dir.path()).scan().unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].pid, 100);
        assert!(got[0].path.ends_with("22222222.jsonl"));
    }

    #[test]
    fn earlier_lists_project_chats_newest_first_excluding_current() {
        let dir = tempfile::tempdir().unwrap();
        project(dir.path(), "x", "/app/x");
        let a = chat(dir.path(), "x", "session-2026-03-12T11-29-aaaaaaaa.jsonl");
        std::thread::sleep(std::time::Duration::from_millis(5));
        let b = chat(dir.path(), "x", "session-2026-03-12T19-40-bbbbbbbb.json");

        let got = source(dir.path()).earlier("/app/x", &b.to_string_lossy());
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].path, a.to_string_lossy());
        assert_eq!(got[0].id, "aaaaaaaa");
        let started = got[0].started.expect("start from file name");
        assert_eq!(
            started.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
            "2026-03-12T11:29:00Z"
        );
        assert!(source(dir.path()).earlier("/app/missing", "").is_empty());
    }

    #[test]
    fn subagents_list_under_parent_id_and_link_back() {
        let dir = tempfile::tempdir().unwrap();
        let parent_id = "18773b34-b99c-44a7-af47-38461735579b";
        let parent = chat(dir.path(), "x", "session-2026-12-27T08-59-18773b34.jsonl");
        fs::write(&parent, format!("{HEADER}\n")).unwrap();
        let subdir = dir.path().join("tmp/x/chats").join(parent_id);
        fs::create_dir_all(&subdir).unwrap();
        let sub = subdir.join("agent-1.jsonl");
        fs::write(
            &sub,
            "{\"sessionId\":\"99999999-0000-0000-0000-000000000000\",\"projectHash\":\"abc\",\"startTime\":\"2026-12-27T09:00:00Z\",\"kind\":\"subagent\"}\n{\"id\":\"s1\",\"type\":\"gemini\",\"content\":\"working\",\"model\":\"gemini-x\"}\n",
        )
        .unwrap();

        let src = source(dir.path());
        let got = src.subagent_paths(&[parent.to_string_lossy().into_owned()]);
        let parent_s = parent.to_string_lossy();
        assert_eq!(
            got[parent_s.as_ref()],
            vec![sub.to_string_lossy().into_owned()]
        );

        let s = src.load(&sub).unwrap();
        assert_eq!(s.parent_session, parent.to_string_lossy());
    }
}
