//! Polls every registered source: scans its processes and reads what was
//! appended to their transcripts since the previous poll. Each `poll`
//! reads only the new lines. Sources are stateless about transcripts —
//! the feed owns the readers, keyed by (kind, path), so a source only
//! supplies discovery, a parser factory, and transcript locations.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::Path;
use std::rc::Rc;

use crate::source::{Discovered, Kind, LiveSession, Source};
use crate::transcript::{Record, Session, TranscriptReader};

/// Feed is not safe for concurrent use; poll from one thread at a time.
pub struct Feed {
    sources: Vec<Box<dyn Source>>,
    /// Transcript readers seen by the last poll, by (kind, path).
    trs: HashMap<(Kind, String), Transcript>,
    /// Live sessions seen by the last poll, in first-seen order: a session
    /// keeps its position for as long as it stays live, whatever order
    /// this poll's scans returned, and new sessions append at the end.
    live: Vec<LiveSession>,
    /// Subagent transcripts seen by the last poll, by path.
    subs: HashMap<String, Session>,
}

struct Transcript {
    reader: Box<dyn TranscriptReader>,
    recs: Rc<Vec<Record>>,
}

impl Feed {
    /// Follows the sessions of every source in `sources` (in order).
    pub fn new(sources: Vec<Box<dyn Source>>) -> Self {
        Feed {
            sources,
            trs: HashMap::new(),
            live: Vec::new(),
            subs: HashMap::new(),
        }
    }

    fn source_for(&self, kind: Kind) -> Option<&dyn Source> {
        self.sources.iter().find(|s| s.kind() == kind).map(|s| &**s)
    }

    /// Live sessions seen by the last poll.
    pub fn live(&self) -> &[LiveSession] {
        &self.live
    }

    /// Subagent transcripts seen by the last poll, by path.
    pub fn subs(&self) -> &HashMap<String, Session> {
        &self.subs
    }

    /// Earlier transcripts of a `kind` session in the worktree at `cwd`,
    /// newest first. Empty for an unregistered kind.
    pub fn earlier(&self, kind: Kind, cwd: &str, current: &str) -> Vec<crate::transcript::Earlier> {
        self.source_for(kind)
            .map(|s| s.earlier(cwd, current))
            .unwrap_or_default()
    }

    /// Reads one earlier transcript of a `kind` session in full.
    pub fn load(&self, kind: Kind, path: &Path) -> io::Result<Session> {
        match self.source_for(kind) {
            Some(s) => s.load(path),
            None => Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("no source registered for {:?}", kind),
            )),
        }
    }

    /// Display label for an earlier transcript of a `kind` session.
    pub fn label(&self, kind: Kind, path: &Path) -> String {
        self.source_for(kind)
            .map(|s| s.label(path))
            .unwrap_or_default()
    }

    /// Scans every source and reads what was appended to their transcripts
    /// since the previous call. A failing transcript does not stop the
    /// others; the first such error is returned after the state is updated.
    pub fn poll(&mut self) -> io::Result<()> {
        let mut found: Vec<Discovered> = Vec::new();
        for s in &self.sources {
            found.extend(s.scan()?);
        }
        // Snapshot the previous order (lightweight keys only) before dropping
        // last poll's sessions, so each transcript's record list has one
        // owner again and the append below happens in place, without a copy.
        let prev: Vec<PrevKey> = self.live.iter().map(PrevKey::of).collect();
        self.live.clear();

        let mut first: Option<io::Error> = None;
        // Two processes may name the same transcript; it is read once per poll.
        let mut cur: HashMap<(Kind, String), Session> = HashMap::with_capacity(found.len());
        let mut live: Vec<LiveSession> = Vec::with_capacity(found.len());
        for d in found {
            let key = (d.kind, d.path.clone());
            let mut ls = LiveSession::from(d);
            if !ls.path.is_empty() {
                if !cur.contains_key(&key) {
                    let (s, err) = self.read_transcript(ls.kind, &ls.path.clone());
                    if let Some(e) = err {
                        first.get_or_insert(e);
                    }
                    cur.insert(key.clone(), s);
                }
                ls.session = cur[&key].clone();
            }
            live.push(ls);
        }
        self.subs = self.walk_subs(&live, &mut first);
        self.trs
            .retain(|k, _| cur.contains_key(k) || self.subs.contains_key(&k.1));
        self.live = stabilize(&prev, live);
        first.map_or(Ok(()), Err)
    }

    /// Reads the subagent trees under every live session, level by level:
    /// a subagent's own subagents are discovered from its transcript in
    /// turn. Unchanged transcripts are reused from the previous poll
    /// (mtime compared rather than re-read). Depth is capped so a
    /// misbehaving source cannot loop forever.
    fn walk_subs(
        &mut self,
        live: &[LiveSession],
        first: &mut Option<io::Error>,
    ) -> HashMap<String, Session> {
        let prev = std::mem::take(&mut self.subs);
        let mut subs: HashMap<String, Session> = HashMap::new();
        let mut frontier: Vec<(Kind, String)> =
            live.iter().map(|l| (l.kind, l.path.clone())).collect();
        for _ in 0..8 {
            if frontier.iter().all(|(_, p)| p.is_empty()) {
                break;
            }
            // Group the frontier by kind; each source lists its own children.
            let mut by_kind: Vec<(Kind, Vec<String>)> = Vec::new();
            for (kind, p) in &frontier {
                match by_kind.iter_mut().find(|(k, _)| k == kind) {
                    Some((_, ps)) => ps.push(p.clone()),
                    None => by_kind.push((*kind, vec![p.clone()])),
                }
            }
            let mut next: Vec<(Kind, String)> = Vec::new();
            for (kind, parents) in &by_kind {
                let Some(src) = self.source_for(*kind) else {
                    continue;
                };
                let candidates = src.subagent_paths(parents);
                for paths in candidates.into_values() {
                    for path in paths {
                        next.push((*kind, path.clone()));
                        let stale = prev
                            .get(&path)
                            .and_then(|s| s.modified)
                            .map(|m| {
                                std::fs::metadata(&path)
                                    .and_then(|md| md.modified())
                                    .map(|now| now != m)
                                    .unwrap_or(true)
                            })
                            .unwrap_or(true);
                        if stale {
                            let (s, err) = self.read_transcript(*kind, &path);
                            if let Some(e) = err {
                                first.get_or_insert(e);
                            }
                            subs.insert(path, s);
                        } else if let Some(s) = prev.get(&path) {
                            subs.insert(path.clone(), s.clone());
                        }
                    }
                }
            }
            if next.is_empty() {
                break;
            }
            frontier = next;
        }
        subs
    }

    /// The transcript at `path` with every record read so far, and the read
    /// error if the append failed. Records read before the error are kept.
    fn read_transcript(&mut self, kind: Kind, path: &str) -> (Session, Option<io::Error>) {
        let key = (kind, path.to_string());
        if !self.trs.contains_key(&key) {
            // Only called with a kind a registered source scanned or
            // listed, so its source is registered by construction.
            let reader = self
                .source_for(kind)
                .expect("only called with a scanned or listed kind")
                .reader(path);
            self.trs.insert(
                key.clone(),
                Transcript {
                    reader,
                    recs: Rc::new(Vec::new()),
                },
            );
        }
        let tr = self.trs.get_mut(&key).expect("inserted above");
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
        let s = tr.reader.state().to_session(path, Rc::clone(&tr.recs));
        (s, err)
    }
}

/// Identity of a live session for ordering across polls: its transcript
/// path when it has one, else its pid. Keyed by path, a claim swap between
/// two processes in one worktree keeps each session at its own position —
/// only the pid shown on the row changes.
#[derive(PartialEq, Eq, Hash)]
struct PrevKey {
    kind: Kind,
    id: String,
    pid: u32,
    /// True when `id` is the synthetic pid form (no transcript path yet).
    by_pid: bool,
}

impl PrevKey {
    fn of(ls: &LiveSession) -> PrevKey {
        if ls.path.is_empty() {
            PrevKey {
                kind: ls.kind,
                id: format!("pid:{}", ls.pid),
                pid: ls.pid,
                by_pid: true,
            }
        } else {
            PrevKey {
                kind: ls.kind,
                id: ls.path.clone(),
                pid: ls.pid,
                by_pid: false,
            }
        }
    }
}

/// Reorders this poll's sessions into the previous poll's relative order
/// (matched by [`PrevKey`]); sessions never seen before append in scan
/// order. A process-only session that gains a transcript (or loses one)
/// keeps its place via its pid (pid 0 never matches: several sessions may
/// share it). Duplicate keys match occurrence by occurrence.
fn stabilize(prev: &[PrevKey], live: Vec<LiveSession>) -> Vec<LiveSession> {
    let mut unmatched: HashMap<(Kind, String, bool), VecDeque<usize>> = HashMap::new();
    for (i, p) in prev.iter().enumerate() {
        unmatched
            .entry((p.kind, p.id.clone(), p.by_pid))
            .or_default()
            .push_back(i);
    }
    let mut slot: Vec<Option<usize>> = vec![None; live.len()];
    let mut used: Vec<bool> = vec![false; prev.len()];
    for (i, ls) in live.iter().enumerate() {
        let key = PrevKey::of(ls);
        if let Some(q) = unmatched.get_mut(&(key.kind, key.id.clone(), key.by_pid)) {
            if let Some(p) = q.pop_front() {
                slot[i] = Some(p);
                used[p] = true;
            }
        }
    }
    // Pid-form <-> path-form transition for the same process.
    for (i, ls) in live.iter().enumerate() {
        if slot[i].is_some() || ls.pid == 0 {
            continue;
        }
        let key = PrevKey::of(ls);
        let p = prev
            .iter()
            .enumerate()
            .find(|(j, p)| {
                !used[*j] && p.kind == key.kind && p.pid == ls.pid && p.by_pid != key.by_pid
            })
            .map(|(j, _)| j);
        if let Some(p) = p {
            slot[i] = Some(p);
            used[p] = true;
        }
    }
    let mut order: Vec<usize> = (0..live.len()).filter(|i| slot[*i].is_some()).collect();
    order.sort_by_key(|i| slot[*i].unwrap());
    order.extend((0..live.len()).filter(|i| slot[*i].is_none()));
    let mut live = live;
    // Reorder in place via a taken copy: live is poll-sized, sessions are
    // Rc-backed, so this moves handles, not transcript data.
    let taken: Vec<LiveSession> = std::mem::take(&mut live);
    let mut slots: Vec<Option<LiveSession>> = taken.into_iter().map(Some).collect();
    let mut out = Vec::with_capacity(slots.len());
    for i in order {
        out.push(slots[i].take().expect("each index once"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ls(kind: Kind, pid: u32, path: &str) -> LiveSession {
        LiveSession {
            kind,
            pid,
            cwd: String::new(),
            path: path.to_string(),
            session: Session::default(),
        }
    }

    fn paths(live: &[LiveSession]) -> Vec<(u32, &str)> {
        live.iter().map(|l| (l.pid, l.path.as_str())).collect()
    }

    #[test]
    fn keeps_previous_order_when_scan_reorders() {
        let prev: Vec<PrevKey> = [
            ls(Kind::Omp, 1, "/a"),
            ls(Kind::Omp, 2, "/b"),
            ls(Kind::Omp, 3, "/c"),
        ]
        .iter()
        .map(PrevKey::of)
        .collect();
        // Scan now returns the reverse, drops /b, adds /d.
        let live = stabilize(
            &prev,
            vec![
                ls(Kind::Omp, 4, "/d"),
                ls(Kind::Omp, 3, "/c"),
                ls(Kind::Omp, 1, "/a"),
            ],
        );
        assert_eq!(paths(&live), vec![(1, "/a"), (3, "/c"), (4, "/d")]);
    }

    #[test]
    fn pid_only_session_keeps_place_when_transcript_appears() {
        let prev: Vec<PrevKey> = [ls(Kind::Omp, 1, "/a"), ls(Kind::Omp, 2, "")]
            .iter()
            .map(PrevKey::of)
            .collect();
        let live = stabilize(
            &prev,
            vec![ls(Kind::Omp, 9, "/other"), ls(Kind::Omp, 2, "/b")],
        );
        assert_eq!(paths(&live), vec![(2, "/b"), (9, "/other")]);
    }

    #[test]
    fn claim_swap_keeps_session_positions() {
        let prev: Vec<PrevKey> = [ls(Kind::Claude, 1, "/x"), ls(Kind::Claude, 2, "/y")]
            .iter()
            .map(PrevKey::of)
            .collect();
        // Pids swapped which transcript they claim.
        let live = stabilize(
            &prev,
            vec![ls(Kind::Claude, 1, "/y"), ls(Kind::Claude, 2, "/x")],
        );
        assert_eq!(paths(&live), vec![(2, "/x"), (1, "/y")]);
    }
}
