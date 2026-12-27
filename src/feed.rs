//! Reads the omp processes running now and the transcript each one names. Each
//! `poll` reads only what was appended since the previous one.

use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::rc::Rc;

use crate::discover::{self, Process};
use crate::sessions::{Reader, Record, Session};
use crate::subagents;

/// Feed is not safe for concurrent use; poll from one thread at a time.
pub struct Feed {
    proc_root: PathBuf,
    /// omp's terminal-to-transcript map; see discover::scan.
    term_dir: PathBuf,
    /// Transcripts seen by the last poll, by path.
    trs: HashMap<String, Transcript>,
    /// omp processes seen by the last poll, sorted by PID.
    live: Vec<LiveSession>,
    /// Subagent transcripts seen by the last poll, by path.
    subs: std::collections::HashMap<String, Session>,
}

struct Transcript {
    reader: Reader,
    recs: Rc<Vec<Record>>,
}

/// One omp process found by the last poll.
#[derive(Debug, Clone)]
pub struct LiveSession {
    pub process: Process,
    /// The transcript named by `process.path`, read up to the last poll. Default
    /// (empty) when the process has no transcript path.
    pub session: Session,
}

impl Feed {
    /// Follows the omp processes under `proc_root`, with transcripts resolved
    /// through `term_dir`.
    pub fn new(proc_root: impl Into<PathBuf>, term_dir: impl Into<PathBuf>) -> Self {
        Feed {
            proc_root: proc_root.into(),
            term_dir: term_dir.into(),
            trs: HashMap::new(),
            live: Vec::new(),
            subs: HashMap::new(),
        }
    }

    /// Live omp processes seen by the last poll, sorted by PID.
    pub fn live(&self) -> &[LiveSession] {
        &self.live
    }

    /// Subagent transcripts seen by the last poll, by path.
    pub fn subs(&self) -> &std::collections::HashMap<String, Session> {
        &self.subs
    }

    /// Scans the omp processes and reads what was appended to their transcripts
    /// since the previous call. A failing transcript does not stop the others;
    /// the first such error is returned after the state is updated.
    pub fn poll(&mut self) -> io::Result<()> {
        let procs = discover::scan(&self.proc_root, &self.term_dir)?;
        // Drop last poll's sessions first so each transcript's record list has
        // one owner again and the append below happens in place, without a copy.
        self.live.clear();

        let mut first: Option<io::Error> = None;
        // Two processes may name the same transcript; it is read once per poll.
        let mut cur: HashMap<String, Session> = HashMap::with_capacity(procs.len());
        let mut live = Vec::with_capacity(procs.len());
        for p in procs {
            let session = if p.path.is_empty() {
                Session::default()
            } else {
                if !cur.contains_key(&p.path) {
                    let (s, err) = self.read_transcript(&p.path);
                    if let Some(e) = err {
                        first.get_or_insert(e);
                    }
                    cur.insert(p.path.clone(), s);
                }
                cur[&p.path].clone()
            };
            live.push(LiveSession { process: p, session });
        }
        // Subagents spawn inside their parent's process. Their transcripts
        // sit beside the parent's, and a subagent's own subagents beside its.
        // Walk the tree so every level is read; changed check compares
        // mtimes rather than re-reading unchanged files.
        let mut parents: Vec<String> = live.iter().map(|l| l.session.path.clone()).collect();
        let mut subs: HashMap<String, Session> = HashMap::new();
        let mut generation = 0;
        loop {
            generation += 1;
            if generation > 8 || parents.iter().all(|p| p.is_empty()) {
                break;
            }
            let candidates = subagents::by_parent(&parents);
            if candidates.is_empty() {
                break;
            }
            let mut next: Vec<String> = Vec::new();
            let mut read_any = false;
            for paths in candidates.values() {
                for path in paths {
                    next.push(path.clone());
                    let stale = self
                        .subs
                        .get(path)
                        .and_then(|s| s.modified)
                        .map(|m| {
                            std::fs::metadata(path)
                                .and_then(|md| md.modified())
                                .map(|now| now != m)
                                .unwrap_or(true)
                        })
                        .unwrap_or(true);
                    if stale {
                        let (s, err) = self.read_transcript(path);
                        if let Some(e) = err {
                            first.get_or_insert(e);
                        }
                        subs.insert(path.clone(), s);
                        read_any = true;
                    } else if let Some(s) = self.subs.get(path) {
                        subs.insert(path.clone(), s.clone());
                    }
                }
            }
            // Stop when nothing new was read and the frontier repeats.
            if !read_any && next.iter().all(|p| subs.contains_key(p)) {
                // Still walk one more level for grandchildren discovered
                // this round; their parents are now in `next`.
                parents = next;
                if parents.iter().all(|p| {
                    subagents::by_parent(std::slice::from_ref(p)).is_empty()
                }) {
                    break;
                }
                continue;
            }
            parents = next;
        }
        self.subs = subs;
        self.trs.retain(|p, _| {
            cur.contains_key(p)
                || self.subs.contains_key(p)
        });
        self.live = live;
        first.map_or(Ok(()), Err)
    }

    /// The transcript at `path` with every record read so far, and the read
    /// error if the append failed. Records read before the error are kept.
    fn read_transcript(&mut self, path: &str) -> (Session, Option<io::Error>) {
        let tr = self.trs.entry(path.to_string()).or_insert_with(|| Transcript {
            reader: Reader::new(path),
            recs: Rc::new(Vec::new()),
        });
        let res = tr.reader.read_new();
        if tr.reader.restarted() {
            tr.recs = Rc::new(Vec::new());
        }
        let err = match res {
            Ok(recs) => {
                Rc::make_mut(&mut tr.recs).extend(recs);
                None
            }
            Err(e) => Some(e),
        };
        let r = &tr.reader;
        let s = Session {
            path: path.to_string(),
            id: r.id.clone(),
            parent_session: r.parent_session.clone(),
            exited: r.exited,
            cwd: r.cwd.clone(),
            title: r.title.clone(),
            model: r.model.clone(),
            model_tokens: r.model_tokens.clone(),
            model_msgs: r.model_msgs.clone(),
            started: r.started,
            modified: r.modified,
            last: r.last.clone(),
            records: Rc::clone(&tr.recs),
        };
        (s, err)
    }
}
