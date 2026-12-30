//! Linux desktop notifications for agent state transitions, sent with
//! `notify-send` (libnotify). Opt-in: the caller decides whether they fire
//! at all. A missing `notify-send` is silently ignored, and spawning it
//! never blocks the caller.

use std::collections::HashSet;
use std::process::{Command, Stdio};

use crate::model::Agent;
use crate::status::State;

use super::text::one_line;

/// One desktop notification to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub body: String,
    /// `notify-send` urgency: "normal" for waiting, "low" for done.
    pub urgency: &'static str,
}

/// Notifications for the change from `prev` to `next` agents, matched by
/// [`Agent::key`]: an agent known before that now waits, and an agent known
/// before that is now gone (done). Agents that appear for the first time
/// never notify, so the first poll after launch stays quiet.
pub fn transitions(prev: &[Agent], next: &[Agent]) -> Vec<Notice> {
    let mut out = Vec::new();
    for ag in next {
        if ag.state != State::Waiting {
            continue;
        }
        let Some(before) = prev.iter().find(|a| a.key == ag.key) else {
            continue;
        };
        if before.state == State::Waiting {
            continue;
        }
        let preview = ag
            .session
            .records
            .iter()
            .rev()
            .find(|r| r.role == "assistant" && !r.text.trim().is_empty())
            .map(|r| one_line(&r.text, 120))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| ag.cwd.clone());
        out.push(Notice {
            title: format!("{} is waiting", label(ag)),
            body: preview,
            urgency: "normal",
        });
    }
    let next_keys: HashSet<&str> = next.iter().map(|a| a.key.as_str()).collect();
    for ag in prev {
        if !next_keys.contains(ag.key.as_str()) {
            out.push(Notice {
                title: format!("{} is done", label(ag)),
                body: ag.cwd.clone(),
                urgency: "low",
            });
        }
    }
    out
}

fn label(ag: &Agent) -> String {
    if ag.name.is_empty() {
        ag.key.clone()
    } else {
        ag.name.clone()
    }
}

/// Shows `notice` via `notify-send`, without waiting for it to exit.
/// Any failure (no binary, no notification daemon) is ignored.
pub fn send(notice: &Notice) {
    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("notify-send")
            .args([
                "--app-name=go-teams",
                &format!("--urgency={}", notice.urgency),
                &notice.title,
                &notice.body,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = notice;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::Kind;
    use crate::transcript::{Record, Session};
    use std::rc::Rc;

    fn agent(key: &str, name: &str, state: State) -> Agent {
        Agent {
            kind: Kind::Omp,
            key: key.into(),
            pid: 0,
            cwd: format!("/work/{name}"),
            name: name.into(),
            model: String::new(),
            state,
            session: Session::default(),
            subs: Vec::new(),
            checkout: None,
        }
    }

    fn waiting_with(text: &str) -> Agent {
        let mut ag = agent("omp:1", "proj", State::Waiting);
        ag.session.records = Rc::new(vec![Record {
            time: None,
            role: "assistant".into(),
            text: text.into(),
        }]);
        ag
    }

    #[test]
    fn waiting_fires_once_on_transition_with_preview() {
        let prev = vec![agent("omp:1", "proj", State::Working)];
        let next = vec![waiting_with("  needs   your\ninput  ")];
        let got = transitions(&prev, &next);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].title, "proj is waiting");
        assert_eq!(got[0].body, "needs your input");
        assert_eq!(got[0].urgency, "normal");
        // Already waiting last poll: no repeat.
        assert!(transitions(&next, &next).is_empty());
    }

    #[test]
    fn first_seen_waiting_agent_stays_quiet() {
        let next = vec![waiting_with("hi")];
        assert!(transitions(&[], &next).is_empty());
    }

    #[test]
    fn disappeared_agent_is_done() {
        let prev = vec![agent("omp:1", "proj", State::Working)];
        let got = transitions(&prev, &[]);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].title, "proj is done");
        assert_eq!(got[0].body, "/work/proj");
        assert_eq!(got[0].urgency, "low");
    }

    #[test]
    fn working_and_idle_transitions_stay_quiet() {
        let prev = vec![agent("omp:1", "proj", State::Working)];
        let next = vec![agent("omp:1", "proj", State::Idle)];
        assert!(transitions(&prev, &next).is_empty());
        assert!(transitions(&next, &next).is_empty());
    }
}
