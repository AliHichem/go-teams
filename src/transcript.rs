//! Transcript types shared by every agent source: the normalized
//! conversation a source's parser produces, and the tailing reader that
//! feeds it lines. A source parses its agent's on-disk format into
//! [`Record`]s and [`State`] updates; the TUI and model never see a wire
//! format. Read-only.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::rc::Rc;
use std::time::SystemTime;

use chrono::{DateTime, FixedOffset};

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

/// Cumulative header state of one transcript file, as written by a
/// [`Parser`]. [`Session`] is this plus the path and the records.
#[derive(Debug, Clone, Default)]
pub struct State {
    /// Session ID from the header record.
    pub id: String,
    /// Parent transcript path from the header record; empty for a top-level
    /// session. Subagents carry the path of the session that spawned them.
    pub parent_session: String,
    /// True once a `session_exit` record ends the transcript.
    pub exited: bool,
    /// Worktree the session ran in, from the header record.
    pub cwd: String,
    /// Latest title record; empty if none.
    pub title: String,
    /// Model of the newest assistant message; empty if none seen.
    pub model: String,
    /// Summed total tokens per model over this transcript.
    pub model_tokens: BTreeMap<String, u64>,
    /// Assistant message count per model over this transcript.
    pub model_msgs: BTreeMap<String, u64>,
    pub started: Option<DateTime<FixedOffset>>,
    /// Transcript mtime at the last read.
    pub modified: Option<SystemTime>,
    pub last: Turn,
}

impl State {
    /// Starts over after the transcript was truncated or replaced. The
    /// identity fields (id, cwd, started) survive until a fresh header
    /// record overwrites them; everything derived from message records goes.
    pub fn reset(&mut self) {
        self.last = Turn::default();
        self.parent_session.clear();
        self.exited = false;
        self.title.clear();
        self.model.clear();
        self.model_tokens.clear();
        self.model_msgs.clear();
    }

    /// This state as a [`Session`] snapshot over `path` and `records`.
    pub fn to_session(&self, path: &str, records: Rc<Vec<Record>>) -> Session {
        Session {
            path: path.to_string(),
            id: self.id.clone(),
            parent_session: self.parent_session.clone(),
            exited: self.exited,
            cwd: self.cwd.clone(),
            title: self.title.clone(),
            model: self.model.clone(),
            model_tokens: self.model_tokens.clone(),
            model_msgs: self.model_msgs.clone(),
            started: self.started,
            modified: self.modified,
            last: self.last.clone(),
            records,
        }
    }
}

/// One transcript file, as read up to the last poll.
#[derive(Debug, Clone, Default)]
pub struct Session {
    pub path: String,
    /// Session ID from the header record.
    pub id: String,
    /// Parent transcript path from the header record; empty for a top-level
    /// session. Subagents carry the path of the session that spawned them.
    pub parent_session: String,
    /// True once a `session_exit` record ends the transcript.
    pub exited: bool,
    /// Worktree the session ran in, from the header record.
    pub cwd: String,
    /// Latest title record; empty if none.
    pub title: String,
    /// Model of the newest assistant message; empty if none seen.
    pub model: String,
    /// Summed total tokens per model over this transcript.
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

/// A transcript of an earlier session in the same worktree. Listed from the
/// file name alone; the file is not opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Earlier {
    pub path: String,
    /// Session start from the file name; None when the name has no timestamp.
    pub started: Option<DateTime<FixedOffset>>,
    /// First eight characters of the session ID from the file name.
    pub id: String,
}

/// Parses one transcript line into the cumulative [`State`] and the new
/// [`Record`]s it carries. One parser per agent source; lines that do not
/// match the source's wire shape are skipped.
pub trait Parser {
    fn apply(&mut self, line: &[u8], st: &mut State, out: &mut Vec<Record>);
}

/// A transcript reader a feed can hold without knowing its source's parser:
/// appends since the last call, restart detection, and the cumulative
/// state. Implemented by [`Reader`] for every file-tailing source.
pub trait TranscriptReader {
    /// Conversation records appended since the previous call.
    fn read_new(&mut self) -> io::Result<Vec<Record>>;
    /// Whether the transcript was truncated or replaced since the previous call.
    fn restarted(&self) -> bool;
    /// Cumulative state, updated by every `read_new` call.
    fn state(&self) -> &State;
}

/// Reads records appended to one transcript since the previous call,
/// parsing each line with `P`. Header fields are updated by every call;
/// `last` and `title` start over when the transcript is truncated or
/// replaced (see [`State::reset`]).
pub struct Reader<P: Parser> {
    st: State,
    p: P,
    t: Tailer,
}

impl<P: Parser> Reader<P> {
    pub fn new(path: impl Into<std::path::PathBuf>, parser: P) -> Self {
        Reader {
            st: State::default(),
            p: parser,
            t: Tailer::new(path),
        }
    }
}

impl<P: Parser> TranscriptReader for Reader<P> {
    fn read_new(&mut self) -> io::Result<Vec<Record>> {
        let lines = self.t.read_new()?;
        if self.t.restarted() {
            self.st.reset();
        }
        self.st.modified = self.t.mod_time();
        let mut recs = Vec::new();
        for line in &lines {
            self.p.apply(line, &mut self.st, &mut recs);
        }
        Ok(recs)
    }

    fn restarted(&self) -> bool {
        self.t.restarted()
    }

    fn state(&self) -> &State {
        &self.st
    }
}

/// Reads a transcript file in full through a fresh reader for `path`.
pub fn load_with(path: &Path, r: &mut dyn TranscriptReader) -> io::Result<Session> {
    let recs = r.read_new()?;
    Ok(r.state().to_session(&path.to_string_lossy(), Rc::new(recs)))
}

/// What an earlier-sessions list shows for a transcript: its title, else the
/// first user message. Empty when the file cannot be read or has neither.
pub fn label_of(s: &Session) -> String {
    if !s.title.is_empty() {
        return s.title.clone();
    }
    s.records
        .iter()
        .find(|r| r.role == "user")
        .map(|r| r.text.clone())
        .unwrap_or_default()
}
