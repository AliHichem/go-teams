//! One agent vendor as a pluggable source. A source knows three things
//! about its agent: which processes are its sessions and which transcript
//! each writes ([`Source::scan`]), how to parse that transcript
//! ([`Source::reader`]), and where its other transcripts live
//! ([`Source::earlier`], [`Source::subagent_paths`]). The feed polls every
//! registered source; the model, status and TUI only ever see the
//! normalized [`LiveSession`]s. Adding an agent is a new `Source` impl in
//! `sources/` plus one entry in the feed's source list — file-tailing
//! sources get `load`/`label` defaults from the trait.

use std::collections::HashMap;
use std::io;
use std::path::Path;

use crate::transcript::{label_of, load_with, Earlier, Session, TranscriptReader};

/// Which agent vendor a session belongs to. Part of every agent's key, so
/// IDs from different vendors never collide.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Omp,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Omp => "omp",
        }
    }
}

/// One running session a source found: its process, its working directory,
/// and the transcript it writes (empty when none is known).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovered {
    pub kind: Kind,
    pub pid: u32,
    pub cwd: String,
    pub path: String,
}

/// One live session with its transcript read up to the last poll.
#[derive(Debug, Clone)]
pub struct LiveSession {
    pub kind: Kind,
    pub pid: u32,
    pub cwd: String,
    /// Transcript the session writes; empty when the source knows none.
    pub path: String,
    /// The transcript at `path`, read up to the last poll. Default (empty)
    /// when the session has no transcript path.
    pub session: Session,
}

impl From<Discovered> for LiveSession {
    fn from(d: Discovered) -> Self {
        LiveSession {
            kind: d.kind,
            pid: d.pid,
            cwd: d.cwd,
            path: d.path,
            session: Session::default(),
        }
    }
}

/// A vendor's transcripts and processes, behind the feed's poll loop.
pub trait Source {
    fn kind(&self) -> Kind;

    /// Sessions running now, in the source's own order (the feed keeps it).
    /// A source with no process table to scan overrides the whole feed
    /// entry point instead; see `feed`.
    fn scan(&self) -> io::Result<Vec<Discovered>>;

    /// A fresh incremental reader for one transcript file.
    fn reader(&self, path: &str) -> Box<dyn TranscriptReader>;

    /// Transcripts of earlier sessions in the worktree at `cwd`, newest
    /// first, `current` left out. Default: the source keeps no history.
    fn earlier(&self, _cwd: &str, _current: &str) -> Vec<Earlier> {
        Vec::new()
    }

    /// Subagent transcript paths under each parent path, keyed by parent.
    /// Default: subagents are not separate transcripts.
    fn subagent_paths(&self, _parents: &[String]) -> HashMap<String, Vec<String>> {
        HashMap::new()
    }

    /// Reads a transcript file in full. Sources whose transcripts are not
    /// files override this (and [`Self::label`]).
    fn load(&self, path: &Path) -> io::Result<Session> {
        let mut r = self.reader(&path.to_string_lossy());
        load_with(path, &mut *r)
    }

    /// What an earlier-sessions list shows for a transcript: its title,
    /// else the first user message. Empty when unreadable or neither.
    fn label(&self, path: &Path) -> String {
        match self.load(path) {
            Ok(s) => label_of(&s),
            Err(_) => String::new(),
        }
    }

}

/// Last path element, following Go's filepath.Base for the inputs used here.
pub fn base(p: &str) -> &str {
    let t = p.trim_end_matches('/');
    if t.is_empty() {
        return if p.is_empty() { "." } else { "/" };
    }
    t.rsplit('/').next().unwrap_or(t)
}
