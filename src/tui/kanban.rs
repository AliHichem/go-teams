//! The kanban ticket model: one card per top-level session in a project
//! (its master checkout, linked worktrees included), bucketed Open /
//! Pending / Closed from the live state. Closed cards come from two
//! sources, deduped by ticket identity: tombstones (agents seen live this
//! run, then gone for [`GONE_POLLS`] polls) and earlier sessions listed by
//! each source. Subagents are never tickets. Pure folding only — the feed
//! reads and label loads stay in `App`.

use std::collections::HashSet;
use std::time::SystemTime;

use chrono::{DateTime, FixedOffset};

use crate::model::Agent;
use crate::source::Kind;
use crate::status::State;
use crate::transcript::Earlier;

/// Consecutive polls an agent must be missing before it counts as closed
/// (one transient scan miss must not close a card).
pub(super) const GONE_POLLS: usize = 2;
/// Earlier sessions taken per (kind, worktree) when backfilling Closed.
pub(super) const EARLIER_PER_WORKTREE: usize = 20;
/// Closed cards kept per project: tombstones newest first, then earlier
/// sessions in source order (newest first).
pub(super) const CLOSED_PER_PROJECT: usize = 50;

/// The board column a ticket sits in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Status {
    /// Live and `Waiting`: worked, unresolved, now on a person.
    Open,
    /// Live and `Working`: in flight, pending completion. (`Idle`
    /// carries no ticket at all — see [`build_all`].)
    Pending,
    /// Gone: a tombstone or an earlier session.
    Closed,
}

impl Status {
    /// Columns in display order.
    pub(super) const ALL: [Status; 3] = [Status::Open, Status::Pending, Status::Closed];

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Status::Open => "OPEN",
            Status::Pending => "PENDING",
            Status::Closed => "CLOSED",
        }
    }

    fn of(state: State) -> Status {
        match state {
            State::Waiting => Status::Open,
            State::Done => Status::Closed,
            // Idle never becomes a ticket (`build_all` skips it); Pending
            // is only the unreachable fallback here.
            State::Working | State::Idle => Status::Pending,
        }
    }
}

/// One kanban card. `id` is the dedupe and selection identity:
/// `<kind>:<transcript path>` when the session has a transcript (the same
/// string an earlier session for it carries), else the agent key.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Ticket {
    pub id: String,
    /// Agent key; empty for an earlier-only ticket.
    pub key: String,
    /// Owning agent's display name (its cwd label), shown beside the
    /// project on the card; empty only for pre-field cache entries.
    pub agent: String,
    pub kind: Kind,
    pub title: String,
    pub model: String,
    /// Project grouping: master-checkout root, else the cwd.
    pub project: String,
    pub cwd: String,
    /// Transcript path; empty for a pid-only session.
    pub path: String,
    pub status: Status,
    pub started: Option<DateTime<FixedOffset>>,
    /// When a tombstone closed; earlier sessions leave this None.
    pub closed_at: Option<SystemTime>,
}

/// The project a live agent groups under: its master checkout, else cwd.
pub(super) fn project_of(ag: &Agent) -> String {
    ag.master().unwrap_or(&ag.cwd).to_string()
}

fn identity(kind: Kind, path: &str, key: &str) -> String {
    if path.is_empty() {
        key.to_string()
    } else {
        format!("{}:{path}", kind.as_str())
    }
}

impl Ticket {
    fn base(ag: &Agent) -> Ticket {
        Ticket {
            id: identity(ag.kind, &ag.session.path, &ag.key),
            key: ag.key.clone(),
            agent: ag.name.clone(),
            kind: ag.kind,
            // The session title when the transcript has one; the agent
            // name (cwd label) until it does.
            title: if ag.session.title.is_empty() {
                ag.name.clone()
            } else {
                ag.session.title.clone()
            },
            model: ag.model.clone(),
            project: project_of(ag),
            cwd: ag.cwd.clone(),
            path: ag.session.path.clone(),
            status: Status::of(ag.state),
            started: ag.session.started,
            closed_at: None,
        }
    }

    /// A live agent's ticket.
    pub(super) fn from_agent(ag: &Agent) -> Ticket {
        Ticket::base(ag)
    }

    /// The Closed ticket left when a live agent disappears.
    pub(super) fn tombstone(ag: &Agent, closed_at: SystemTime) -> Ticket {
        let mut t = Ticket::base(ag);
        t.status = Status::Closed;
        t.closed_at = Some(closed_at);
        t
    }

    /// A Closed ticket backfilled from an earlier session. The title is
    /// the session-id stub until `App` batch-loads the real label.
    pub(super) fn from_earlier(
        kind: Kind,
        agent: &str,
        cwd: &str,
        project: &str,
        e: &Earlier,
    ) -> Ticket {
        Ticket {
            id: identity(kind, &e.path, &e.id),
            key: String::new(),
            agent: agent.to_string(),
            kind,
            title: e.id.clone(),
            model: String::new(),
            project: project.to_string(),
            cwd: cwd.to_string(),
            path: e.path.clone(),
            status: Status::Closed,
            started: e.started,
            closed_at: None,
        }
    }
}

/// The board across all projects, mirroring the agents pane: tickets
/// for live agents that have started work (`Working`/`Waiting`) in pane
/// order, then Closed — tombstones (newest `closed_at` first) followed
/// by earlier sessions — skipping any identity a live or tombstone
/// ticket already has, any live agent key a tombstone carries, and
/// capping Closed at [`CLOSED_PER_PROJECT`] per project. An `Idle`
/// agent has no active task and carries no ticket until it works.
pub(super) fn build_all(live: &[Agent], tombstones: &[Ticket], earlier: &[Ticket]) -> Vec<Ticket> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<Ticket> = Vec::new();
    for ag in live {
        if ag.state == State::Idle {
            continue;
        }
        let t = Ticket::from_agent(ag);
        if seen.insert(t.id.clone()) {
            out.push(t);
        }
    }
    let live_keys: HashSet<&str> = live.iter().map(|a| a.key.as_str()).collect();
    let mut closed_per_project: std::collections::HashMap<String, usize> =
        std::collections::HashMap::new();
    let mut kept = |t: &Ticket, seen: &mut HashSet<String>| -> bool {
        let n = closed_per_project.entry(t.project.clone()).or_insert(0);
        if *n >= CLOSED_PER_PROJECT {
            return false;
        }
        if seen.insert(t.id.clone()) {
            *n += 1;
            true
        } else {
            false
        }
    };

    let mut closed: Vec<Ticket> = tombstones
        .iter()
        .filter(|t| !live_keys.contains(t.key.as_str()))
        .cloned()
        .collect();
    closed.sort_by_key(|t| std::cmp::Reverse(t.closed_at));
    for t in &closed {
        if kept(t, &mut seen) {
            out.push(t.clone());
        }
    }
    for t in earlier {
        if kept(t, &mut seen) {
            out.push(t.clone());
        }
    }
    out
}

/// Buckets tickets into display columns, preserving order within each.
pub(super) fn columns(tickets: &[Ticket]) -> [Vec<&Ticket>; 3] {
    let mut cols: [Vec<&Ticket>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    for t in tickets {
        let i = match t.status {
            Status::Open => 0,
            Status::Pending => 1,
            Status::Closed => 2,
        };
        cols[i].push(t);
    }
    cols
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checkout::Checkout;
    use crate::model::Agent;
    use crate::transcript::Session;

    fn agent(key: &str, cwd: &str, state: State, path: &str) -> Agent {
        let mut session = Session::default();
        session.path = path.into();
        Agent {
            kind: Kind::Omp,
            key: key.into(),
            pid: 1,
            cwd: cwd.into(),
            name: key.into(),
            model: String::new(),
            state,
            session,
            subs: Vec::new(),
            checkout: Some(Checkout {
                top: cwd.into(),
                main: "/app/mveek".into(),
            }),
        }
    }

    #[test]
    fn project_is_the_master_checkout_for_worktrees() {
        let wt = agent("k", "/app/mveek/worktree/jon", State::Working, "/t/a.jsonl");
        assert_eq!(project_of(&wt), "/app/mveek");
        let mut bare = agent("k", "/elsewhere", State::Working, "");
        bare.checkout = None;
        assert_eq!(project_of(&bare), "/elsewhere");
    }

    #[test]
    fn ticket_title_prefers_the_session_title_over_the_agent_name() {
        let mut titled = agent("k", "/app/mveek", State::Working, "/t/a.jsonl");
        titled.session.title = "Fix the pager".into();
        assert_eq!(Ticket::from_agent(&titled).title, "Fix the pager");
        assert_eq!(Ticket::from_agent(&titled).agent, "k");
        assert_eq!(Ticket::tombstone(&titled, SystemTime::UNIX_EPOCH).agent, "k");
        // No title record yet: fall back to the agent name, and a
        // tombstone carries the same choice.
        let untitled = agent("k", "/app/mveek", State::Working, "/t/a.jsonl");
        assert_eq!(Ticket::from_agent(&untitled).title, "k");
        assert_eq!(
            Ticket::tombstone(&titled, SystemTime::UNIX_EPOCH).title,
            "Fix the pager"
        );
    }

    #[test]
    fn status_maps_working_to_pending_waiting_to_open() {
        assert_eq!(Status::of(State::Working), Status::Pending);
        assert_eq!(Status::of(State::Waiting), Status::Open);
        assert_eq!(Status::of(State::Done), Status::Closed);
    }

    #[test]
    fn build_dedupes_live_tombstone_and_earlier_by_path() {
        let live = vec![agent("live", "/app/mveek", State::Working, "/t/live.jsonl")];
        let gone = agent("gone", "/app/mveek", State::Idle, "/t/gone.jsonl");
        let now = SystemTime::now();
        let tomb = Ticket::tombstone(&gone, now);
        let earlier = vec![
            Ticket::from_earlier(
                Kind::Omp,
                "mveek",
                "/app/mveek",
                "/app/mveek",
                &Earlier {
                    path: "/t/live.jsonl".into(),
                    started: None,
                    id: "live".into(),
                },
            ),
            Ticket::from_earlier(
                Kind::Omp,
                "mveek",
                "/app/mveek",
                "/app/mveek",
                &Earlier {
                    path: "/t/gone.jsonl".into(),
                    started: None,
                    id: "gone".into(),
                },
            ),
            Ticket::from_earlier(
                Kind::Omp,
                "mveek",
                "/app/mveek",
                "/app/mveek",
                &Earlier {
                    path: "/t/old.jsonl".into(),
                    started: None,
                    id: "old".into(),
                },
            ),
        ];
        let board = build_all(&live, std::slice::from_ref(&tomb), &earlier);
        let ids: Vec<&str> = board.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(
            ids,
            ["omp:/t/live.jsonl", "omp:/t/gone.jsonl", "omp:/t/old.jsonl"]
        );
        assert_eq!(board[1].closed_at, Some(now));
        assert_eq!(board[2].title, "old");
        // Live, tombstone and earlier tickets each carry their agent name.
        assert_eq!(board[0].agent, "live");
        assert_eq!(board[1].agent, "gone");
        assert_eq!(board[2].agent, "mveek");
        // A tombstone for a revived agent (same key live again) drops out.
        let back = vec![agent("gone", "/app/mveek", State::Waiting, "/t/gone.jsonl")];
        let board = build_all(&back, std::slice::from_ref(&tomb), &[]);
        assert_eq!(board.len(), 1);
        assert_eq!(board[0].status, Status::Open);
    }

    #[test]
    fn build_all_includes_every_project_and_caps_each() {
        // Live agents from two projects both appear.
        let mut other = agent(
            "other",
            "/app/contrib/psmem",
            State::Working,
            "/t/other.jsonl",
        );
        other.checkout = Some(Checkout {
            top: "/app/contrib/psmem".into(),
            main: "/app/contrib/psmem".into(),
        });
        let live = vec![
            agent("live", "/app/mveek", State::Working, "/t/live.jsonl"),
            other,
        ];
        let board = build_all(&live, &[], &[]);
        assert_eq!(board.len(), 2);
        assert!(board.iter().all(|t| t.status == Status::Pending));

        // Closed caps apply per project, not globally.
        let tomb = |i: usize, main: &str| {
            let mut ag = agent(
                &format!("{main}-{i}"),
                main,
                State::Idle,
                &format!("/t/{main}-{i}.jsonl"),
            );
            ag.checkout = Some(Checkout {
                top: main.into(),
                main: main.into(),
            });
            Ticket::tombstone(&ag, SystemTime::UNIX_EPOCH)
        };
        let mut tombstones: Vec<Ticket> = (0..CLOSED_PER_PROJECT + 5)
            .map(|i| tomb(i, "/app/mveek"))
            .chain((0..3).map(|i| tomb(i, "/app/contrib/psmem")))
            .collect();
        tombstones.reverse();
        let board = build_all(&[], &tombstones, &[]);
        assert_eq!(board.len(), CLOSED_PER_PROJECT + 3);
    }
}
