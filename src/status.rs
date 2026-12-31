//! Derives an agent's live state from its newest transcript turn.

use std::time::{Duration, SystemTime};

use crate::transcript::Turn;

/// How long a transcript may go unwritten before its agent counts as idle,
/// whatever its last message was.
pub const STALE_AFTER: Duration = Duration::from_secs(10 * 60);

/// What an agent is doing now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// A turn or a tool call is pending.
    Working,
    /// The last message is an answer; the agent waits on a person.
    Waiting,
    /// No transcript, or nothing written for STALE_AFTER.
    Idle,
    /// A subagent whose transcript has a session_exit record.
    Done,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Working => "working",
            State::Waiting => "waiting",
            State::Idle => "idle",
            State::Done => "done",
        }
    }
}

/// Derives an agent's state from the newest turn of its transcript. `modified`
/// is the transcript's last write time (None when never read) and `now` the
/// reference clock.
pub fn classify(last: &Turn, modified: Option<SystemTime>, now: SystemTime) -> State {
    let Some(m) = modified else {
        return State::Idle;
    };
    // A write time after `now` is not stale.
    if now.duration_since(m).is_ok_and(|age| age > STALE_AFTER) {
        return State::Idle;
    }
    match last.role.as_str() {
        "user" | "toolResult" => State::Working,
        "assistant" if last.tool_calls => State::Working,
        "assistant" => State::Waiting,
        _ => State::Idle,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(role: &str, tool_calls: bool) -> Turn {
        Turn {
            role: role.into(),
            tool_calls,
        }
    }

    #[test]
    fn newest_turn_decides_state() {
        let now = SystemTime::now();
        let fresh = Some(now);
        assert_eq!(classify(&turn("user", false), fresh, now), State::Working);
        assert_eq!(
            classify(&turn("toolResult", false), fresh, now),
            State::Working
        );
        assert_eq!(
            classify(&turn("assistant", true), fresh, now),
            State::Working
        );
        assert_eq!(
            classify(&turn("assistant", false), fresh, now),
            State::Waiting
        );
    }

    #[test]
    fn stale_or_unread_transcript_is_idle() {
        let now = SystemTime::now();
        let old = now - STALE_AFTER - Duration::from_secs(1);
        assert_eq!(classify(&turn("user", false), Some(old), now), State::Idle);
        assert_eq!(classify(&turn("user", false), None, now), State::Idle);
    }
}
