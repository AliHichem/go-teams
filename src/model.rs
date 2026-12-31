//! Folds the live sessions from every source into the agents the TUI shows.

use std::path::Path;
use std::time::SystemTime;

use crate::checkout::{self, Checkout};
use crate::source::{base, Kind, LiveSession};
use crate::status::{self, State};
use crate::transcript::Session;

/// One running agent session.
#[derive(Debug, Clone)]
pub struct Agent {
    /// Which agent vendor this session belongs to.
    pub kind: Kind,
    /// "<kind>:<session id>", or "<kind>:pid:<n>" when the source has no
    /// transcript ID for the session. Unique across sources.
    pub key: String,
    pub pid: u32,
    /// Working directory of the process.
    pub cwd: String,
    /// Short label: the base of cwd. When agents share it, their parent dir is
    /// prefixed; when that still collides, the session key is appended.
    pub name: String,
    /// Model of the session's newest assistant message; empty if none yet.
    pub model: String,
    pub state: State,
    /// Transcript the conversation comes from; default when the process has none.
    pub session: Session,
    /// Subagents spawned by this session, in spawn order.
    pub subs: Vec<Sub>,
    /// Git checkout the cwd is in; None outside git.
    pub checkout: Option<Checkout>,
}

impl Agent {
    /// Base of the agent's working directory. Avatars are keyed by it.
    pub fn dir(&self) -> &str {
        base(&self.cwd)
    }

    /// Whether the cwd is in the master checkout (not a linked worktree).
    pub fn is_master(&self) -> bool {
        self.checkout.as_ref().is_some_and(Checkout::is_master)
    }

    /// Root of the master checkout this agent's worktree belongs to; the
    /// agent's own root when it is in the master. None outside git.
    pub fn master(&self) -> Option<&str> {
        self.checkout.as_ref().map(|c| c.main.as_str())
    }
}

/// One subagent of an [`Agent`]: a child session the agent ran. Its state
/// is derived from its own transcript like an agent's, except an exited
/// transcript is [`State::Done`].
#[derive(Debug, Clone)]
pub struct Sub {
    /// Spawn name from the task (the transcript file's stem).
    pub name: String,
    pub state: State,
    /// Model of the subagent's newest assistant message; empty if none yet.
    pub model: String,
    /// Subagents this subagent spawned, in spawn order.
    pub subs: Vec<Sub>,
    /// Transcript the activity comes from.
    pub session: Session,
}

/// One agent per live process, in the order given. State is derived from each
/// transcript's newest turn as of `now`. `subs` maps every subagent
/// transcript by path; `tree` links them under their agents.
pub fn fold_with(
    live: &[LiveSession],
    subs: &std::collections::HashMap<String, Session>,
    now: SystemTime,
) -> Vec<Agent> {
    let mut agents = fold(live, now);
    for ag in &mut agents {
        ag.subs = tree(&ag.session, subs, now);
    }
    agents
}

/// A subagent's state: `Done` once it has exited or its newest turn is a
/// finished assistant reply (it has returned to its parent; a follow-up
/// message to it appends a user record and wakes it again), else the usual
/// classification from its newest turn.
pub fn sub_state(s: &Session, now: SystemTime) -> State {
    if s.exited || (s.last.role == "assistant" && !s.last.tool_calls) {
        State::Done
    } else {
        status::classify(&s.last, s.modified, now)
    }
}

/// One agent per live process, in the order given. State is derived from each
/// transcript's newest turn as of `now`.
pub fn fold(live: &[LiveSession], now: SystemTime) -> Vec<Agent> {
    let mut agents: Vec<Agent> = live
        .iter()
        .map(|ls| {
            let s = &ls.session;
            let key = if s.id.is_empty() {
                format!("{}:pid:{}", ls.kind.as_str(), ls.pid)
            } else {
                format!("{}:{}", ls.kind.as_str(), s.id)
            };
            Agent {
                kind: ls.kind,
                key,
                pid: ls.pid,
                cwd: ls.cwd.clone(),
                name: String::new(),
                model: s.model.clone(),
                state: status::classify(&s.last, s.modified, now),
                session: s.clone(),
                subs: Vec::new(),
                checkout: checkout::of(Path::new(&ls.cwd)),
            }
        })
        .collect();
    assign_names(&mut agents);
    agents
}

/// Sets each agent's `name` to the shortest of its labels that no other agent
/// shares: the dir base, then parent/base, then base plus the session key's
/// first eight characters (keys are unique, so the last level always works).
fn assign_names(agents: &mut [Agent]) {
    let mut chosen: Vec<Option<String>> = vec![None; agents.len()];
    for level in 0..3 {
        let labels: Vec<String> = agents.iter().map(|a| label(a, level)).collect();
        for (i, slot) in chosen.iter_mut().enumerate() {
            let unique = labels.iter().filter(|l| **l == labels[i]).count() == 1;
            if slot.is_none() && (unique || level == 2) {
                *slot = Some(labels[i].clone());
            }
        }
    }
    for (a, name) in agents.iter_mut().zip(chosen) {
        a.name = name.unwrap_or_default();
    }
}

/// Builds the transcript's subagent tree from `sessions`, keyed by path. A
/// transcript only joins the tree when its header's `parentSession` names
/// the transcript it hangs under, so `changes.jsonl` logs stay out. Cycles
/// cannot form because a subagent's path lives under its parent's stem.
pub fn tree(
    root: &Session,
    sessions: &std::collections::HashMap<String, Session>,
    now: SystemTime,
) -> Vec<Sub> {
    fn build(
        path: &str,
        sessions: &std::collections::HashMap<String, Session>,
        now: SystemTime,
        seen: &mut std::collections::HashSet<String>,
    ) -> Vec<Sub> {
        let children: Vec<String> = sessions
            .keys()
            .filter(|p| sessions[*p].parent_session == path && seen.insert((*p).clone()))
            .cloned()
            .collect();
        let mut subs: Vec<Sub> = Vec::new();
        for p in &children {
            let s = &sessions[p];
            // Spawn order is transcript start; file name breaks ties.
            subs.push(Sub {
                // File sources name subs by transcript stem (the spawn
                // name); database sources have no file, so their session
                // title names the sub instead.
                name: if !p.ends_with(".jsonl") && !s.title.is_empty() {
                    s.title.clone()
                } else {
                    Path::new(p)
                        .file_stem()
                        .map(|x| x.to_string_lossy().into_owned())
                        .unwrap_or_default()
                },
                state: sub_state(s, now),
                model: s.model.clone(),
                subs: build(p, sessions, now, seen),
                session: s.clone(),
            });
        }
        subs.sort_by(|a, b| {
            a.session
                .started
                .cmp(&b.session.started)
                .then_with(|| a.name.cmp(&b.name))
        });
        subs
    }
    let mut seen = std::collections::HashSet::new();
    seen.insert(root.path.clone());
    build(&root.path, sessions, now, &mut seen)
}

/// The part of the agent's key after the kind prefix (and after `pid:` for
/// process-only agents), first eight characters: the shortest suffix that
/// still tells same-named agents apart. The vendor itself is shown by the
/// icon picture before the name (see `tui::icon`), not by this text.
fn discriminator(a: &Agent) -> String {
    let rest = a
        .key
        .strip_prefix(&format!("{}:", a.kind.as_str()))
        .unwrap_or(&a.key);
    let rest = rest.strip_prefix("pid:").unwrap_or(rest);
    rest.chars().take(8).collect()
}

fn label(a: &Agent, level: usize) -> String {
    let base = a.dir();
    match level {
        0 => base.to_string(),
        1 => match Path::new(&a.cwd)
            .parent()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().into_owned())
        {
            Some(parent) => format!("{parent}/{base}"),
            None => base.to_string(),
        },
        _ => format!("{base} {}", discriminator(a)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::State;

    fn agent(key: &str, cwd: &str) -> Agent {
        Agent {
            kind: Kind::Omp,
            key: key.into(),
            pid: 0,
            cwd: cwd.into(),
            name: String::new(),
            model: String::new(),
            state: State::Idle,
            session: Default::default(),
            subs: Vec::new(),
            checkout: None,
        }
    }

    fn session(path: &str, parent: &str, exited: bool) -> Session {
        Session {
            path: path.into(),
            parent_session: parent.into(),
            exited,
            last: crate::transcript::Turn {
                role: "assistant".into(),
                tool_calls: true,
            },
            modified: Some(SystemTime::now()),
            ..Default::default()
        }
    }

    #[test]
    fn finished_assistant_turn_is_done() {
        let mut s = session("/s/x.jsonl", "/s/p.jsonl", false);
        s.last = crate::transcript::Turn {
            role: "assistant".into(),
            tool_calls: false,
        };
        assert_eq!(sub_state(&s, SystemTime::now()), State::Done);
        s.last.tool_calls = true;
        assert_eq!(sub_state(&s, SystemTime::now()), State::Working);
    }

    #[test]
    fn tree_links_only_by_parent_header() {
        let root = session("/s/root.jsonl", "", false);
        let mut map = std::collections::HashMap::new();
        map.insert(
            "/s/root/A.jsonl".into(),
            session("/s/root/A.jsonl", "/s/root.jsonl", true),
        );
        map.insert(
            "/s/root/B.jsonl".into(),
            session("/s/root/B.jsonl", "/s/root.jsonl", false),
        );
        map.insert(
            "/s/root/A/C.jsonl".into(),
            session("/s/root/A/C.jsonl", "/s/root/A.jsonl", false),
        );
        map.insert(
            "/s/root/changes.jsonl".into(),
            session("/s/root/changes.jsonl", "", false),
        );
        let subs = tree(&root, &map, SystemTime::now());
        assert_eq!(subs.len(), 2);
        assert_eq!(subs[0].name, "A");
        assert_eq!(subs[0].state, State::Done);
        assert_eq!(subs[0].subs.len(), 1);
        assert_eq!(subs[0].subs[0].name, "C");
        assert_eq!(subs[1].name, "B");
        assert_eq!(subs[1].state, State::Working);
    }

    #[test]
    fn label_shows_clean_discriminator() {
        let omp = agent("omp:01a2b594-2656-7125", "/app/w/src");
        assert_eq!(label(&omp, 2), "src 01a2b594");
        let mut claude_pid = agent("claude:pid:777187", "/app/w/src");
        claude_pid.kind = Kind::Claude;
        assert_eq!(label(&claude_pid, 2), "src 777187");
        let mut claude_sess = agent("claude:33333333-3333", "/app/w/src");
        claude_sess.kind = Kind::Claude;
        assert_eq!(label(&claude_sess, 2), "src 33333333");
    }

    #[test]
    fn names_fall_back_from_dir_to_parent_to_session_key() {
        let mut agents = vec![
            agent("aaaaaaaaaaaa", "/app/x/lili"),
            agent("bbbbbbbbbbbb", "/app/y/src"),
            agent("cccccccccccc", "/app/z/src"),
            agent("dddddddddddd", "/app/w/src"),
            agent("eeeeeeeeeeee", "/app/w/src"),
            agent("ffffffffffff", "/app/x/jon"),
        ];
        assign_names(&mut agents);
        let names: Vec<&str> = agents.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "lili",
                "y/src",
                "z/src",
                "src dddddddd",
                "src eeeeeeee",
                "jon",
            ]
        );
    }
}
