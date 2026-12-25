//! Folds the live omp processes into the agents the TUI shows.

use std::path::Path;
use std::time::SystemTime;

use crate::checkout::{self, Checkout};
use crate::feed::LiveSession;
use crate::sessions::Session;
use crate::status::{self, State};

/// One running omp session.
#[derive(Debug, Clone)]
pub struct Agent {
    /// The session ID, or "pid:<n>" when the process has no transcript.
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
    /// Git checkout the cwd is in; None outside git.
    pub checkout: Option<Checkout>,
}

impl Agent {
    /// Base of the agent's working directory. Avatars are keyed by it.
    pub fn dir(&self) -> &str {
        crate::discover::base(&self.cwd)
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

/// One agent per live process, in the order given. State is derived from each
/// transcript's newest turn as of `now`.
pub fn fold(live: &[LiveSession], now: SystemTime) -> Vec<Agent> {
    let mut agents: Vec<Agent> = live
        .iter()
        .map(|ls| {
            let s = &ls.session;
            let key = if s.id.is_empty() {
                format!("pid:{}", ls.process.pid)
            } else {
                s.id.clone()
            };
            Agent {
                key,
                pid: ls.process.pid,
                cwd: ls.process.cwd.clone(),
                name: String::new(),
                model: s.model.clone(),
                state: status::classify(&s.last, s.modified, now),
                session: s.clone(),
                checkout: checkout::of(Path::new(&ls.process.cwd)),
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
        _ => format!("{base} {}", a.key.chars().take(8).collect::<String>()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::State;

    fn agent(key: &str, cwd: &str) -> Agent {
        Agent {
            key: key.into(),
            pid: 0,
            cwd: cwd.into(),
            name: String::new(),
            model: String::new(),
            state: State::Idle,
            session: Default::default(),
            checkout: None,
        }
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
