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
    /// Trimmed title, else the base of cwd.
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
    live.iter()
        .map(|ls| {
            let s = &ls.session;
            let name = s.title.trim();
            let key = if s.id.is_empty() {
                format!("pid:{}", ls.process.pid)
            } else {
                s.id.clone()
            };
            Agent {
                key,
                pid: ls.process.pid,
                cwd: ls.process.cwd.clone(),
                name: if name.is_empty() {
                    crate::discover::base(&ls.process.cwd).to_string()
                } else {
                    name.to_string()
                },
                model: s.model.clone(),
                state: status::classify(&s.last, s.modified, now),
                session: s.clone(),
                checkout: checkout::of(Path::new(&ls.process.cwd)),
            }
        })
        .collect()
}
