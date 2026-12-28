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
    Claude,
    Gemini,
    Codex,
    Cursor,
    OpenCode,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Omp => "omp",
            Kind::Claude => "claude",
            Kind::Gemini => "gemini",
            Kind::Codex => "codex",
            Kind::Cursor => "cursor",
            Kind::OpenCode => "opencode",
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

    /// Sessions running now, in the source's own order (the feed keeps it
    /// on first sight, then holds each session's first-seen position).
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

/// One process from a `/proc` scan: pid, working directory, argv, and its
/// `/proc/<pid>` directory (for source-specific reads like omp's tty_nr).
#[derive(Debug, Clone)]
pub struct ProcInfo {
    pub pid: u32,
    pub cwd: String,
    pub args: Vec<String>,
    pub dir: std::path::PathBuf,
}

/// Lists the processes under `proc_root`, sorted by PID. Processes that
/// exit or belong to another user during the scan are skipped; callers
/// pick out their vendor's sessions by argv. A process whose cwd link
/// is unreadable (dumpable cleared on exec, common for the Node-based
/// agents) is kept with the nearest readable ancestor's cwd instead of
/// being dropped — argv still identifies it, and the ancestor (usually
/// the launching shell) sits in the session's worktree.
pub fn procs(proc_root: &Path) -> io::Result<Vec<ProcInfo>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(proc_root)? {
        let e = e?;
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if !e.file_type()?.is_dir() {
            continue;
        }
        let dir = e.path();
        let raw = match std::fs::read(dir.join("cmdline")) {
            Ok(raw) => raw,
            Err(err) if skip(&err) => continue,
            Err(err) => return Err(err),
        };
        let cwd = match std::fs::read_link(dir.join("cwd")) {
            Ok(p) => p.to_string_lossy().into_owned(),
            Err(err) if err.kind() == io::ErrorKind::PermissionDenied => {
                ancestor_cwd(proc_root, pid).unwrap_or_default()
            }
            Err(err) if skip(&err) => continue,
            Err(err) => return Err(err),
        };
        out.push(ProcInfo {
            pid,
            cwd,
            args: split_args(&raw),
            dir,
        });
    }
    out.sort_by_key(|p| p.pid);
    Ok(out)
}

/// The cwd of the nearest ancestor of `pid` (via `/proc/<pid>/stat`
/// ppid fields) whose cwd link can be read; None when the chain ends or
/// nothing in it is readable.
fn ancestor_cwd(proc_root: &Path, pid: u32) -> Option<String> {
    let mut pid = pid;
    for _ in 0..16 {
        let stat = std::fs::read_to_string(proc_root.join(pid.to_string()).join("stat")).ok()?;
        // comm may contain spaces or parens; ppid is the second field
        // after the closing paren of "pid (comm) state ppid …".
        let mut fields = stat.rsplit_once(')')?.1.split_whitespace();
        let _state = fields.next()?;
        let ppid: u32 = fields.next()?.parse().ok()?;
        if ppid == 0 || ppid == pid {
            return None;
        }
        if let Ok(p) = std::fs::read_link(proc_root.join(ppid.to_string()).join("cwd")) {
            return Some(p.to_string_lossy().into_owned());
        }
        pid = ppid;
    }
    None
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::Write;
    use std::os::unix::fs::symlink;

    fn fake_proc(root: &Path, pid: u32, ppid: u32, cwd: Option<&Path>) {
        let dir = root.join(pid.to_string());
        fs::create_dir_all(&dir).unwrap();
        let mut f = fs::File::create(dir.join("stat")).unwrap();
        writeln!(f, "{pid} (Main Thread) S {ppid} 0 0").unwrap();
        if let Some(cwd) = cwd {
            symlink(cwd, dir.join("cwd")).unwrap();
        }
    }

    #[test]
    fn ancestor_cwd_walks_the_ppid_chain_to_a_readable_cwd() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("work");
        fs::create_dir_all(&work).unwrap();
        let root = dir.path().join("proc");
        // 100 (cwd unreadable: no link) -> 50 (no link) -> 1 (readable).
        fake_proc(&root, 100, 50, None);
        fake_proc(&root, 50, 1, None);
        fake_proc(&root, 1, 0, Some(&work));
        assert_eq!(
            ancestor_cwd(&root, 100),
            Some(work.to_string_lossy().into_owned())
        );
        // A chain that ends (ppid 0) or points at itself yields None.
        fake_proc(&root, 200, 200, None);
        assert_eq!(ancestor_cwd(&root, 200), None);
        assert_eq!(ancestor_cwd(&root, 999), None);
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
