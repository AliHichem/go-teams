//! Shows the running agent sessions: a top bar, then three panes (the
//! selectable agents list, each session a card (the selected one has a green
//! title); the session pane, tabbed between the project kanban board and
//! the selected session's conversation (details above the chat);
//! and the selected session's details), with a full-width timeline of
//! every agent's activity underneath. Tab cycles keyboard focus between
//! the panes (the focused pane's border is highlighted); up/down then act
//! on the focused pane. `{`/`}` switch the session-pane tab. Terminals
//! narrower than [STACK_BELOW] stack the panes. The feed is polled, so
//! sessions appear and exit, and new transcript messages appear, without
//! a restart; an agent gone for two polls closes its kanban card.

mod avatar;
mod cache;
mod icon;
mod kanban;
mod kitty;
mod notify;
mod text;
mod view;

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::time::{Duration, Instant, SystemTime};

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::style::{Color, Modifier, Style};
use ratatui::Frame;

use crate::feed::Feed;
use crate::model::{self, Agent};
use crate::transcript::{Earlier, Record, Session};
use avatar::{Avatar, Placement};

/// Time between feed polls.
pub const POLL_EVERY: Duration = Duration::from_millis(500);
/// Time between working-spinner frames (ora's `dots2` interval). The
/// redraw only touches the icon cells; Kitty placement dedups unchanged
/// picture placements.
const SPIN_EVERY: Duration = Duration::from_millis(80);
/// Board panes stack vertically narrower than this, columns.
const STACK_BELOW: i32 = 100;
/// Board agents pane width cap, columns. The pane takes 40% of the width,
/// at most this many columns, and only as much of it as the longest
/// name-plus-model row needs (but at least AGENTS_MIN_W).
const AGENTS_W: i32 = 96;
/// Narrowest the wide-layout agents pane gets, columns.
const AGENTS_MIN_W: i32 = 40;
/// Board session details pane width cap, columns; also the earlier-sessions selector's.
const SESSION_W: i32 = 36;
/// Earlier sessions shown in the selector; the rest scroll.
const HIST_VISIBLE: usize = 5;
const HINTS_BOARD: &str = "[Tab] Switch Section  [^/v] Navigate  [{ }] Tabs  [c] Conversation  [t] Tools  [a] Inactive subs  [n] Notify  [q] Quit";
const HINTS_CHAT: &str = "[^/v] Scroll  [[ ]] Earlier  [{ }] Tabs  [Tab] Switch Section  [c/esc] Agents  [t] Tools  [a] Inactive subs  [n] Notify  [q] Quit";
const HINTS_KANBAN: &str = "[^/v][<- >] Navigate  [Enter] Open  [{ }] Tabs  [Tab] Switch Section  [c/esc] Agents  [t] Tools  [a] Inactive subs  [n] Notify  [q] Quit";
const HINTS_STATS: &str =
    "[^/v] Navigate lanes  [Tab] Switch Section  [a] Inactive subs  [n] Notify  [q] Quit";
const HINTS_TIMELINE: &str =
    "[^/v] Navigate  [Tab] Switch Section  [a] Inactive subs  [n] Notify  [q] Quit";

/// Whether styled output (colour, bold, reverse) is emitted, given NO_COLOR
/// and TERM. The Go tool overrides termenv's CI-forced Ascii profile; ratatui
/// does not auto-detect colours, so only NO_COLOR and TERM=dumb disable them.
pub fn colour_for(no_color: bool, term: &str) -> bool {
    !no_color && term != "dumb"
}

/// Whether styled output is emitted for this process.
pub fn colour_enabled() -> bool {
    colour_for(
        std::env::var_os("NO_COLOR").is_some(),
        &std::env::var("TERM").unwrap_or_default(),
    )
}

/// Style palette of the views. With colour off every style is plain.
#[derive(Debug, Clone, Copy)]
pub(super) struct Styles {
    colour: bool,
}

impl Styles {
    pub(super) fn new(colour: bool) -> Self {
        Styles { colour }
    }

    pub(super) fn bold(self) -> Style {
        if self.colour {
            Style::default().add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        }
    }

    pub(super) fn dim(self) -> Style {
        self.fg(8)
    }

    pub(super) fn err(self) -> Style {
        self.fg(1)
    }

    pub(super) fn fg(self, c: u8) -> Style {
        if self.colour {
            Style::default().fg(Color::Indexed(c))
        } else {
            Style::default()
        }
    }

    pub(super) fn bold_fg(self, c: u8) -> Style {
        if self.colour {
            Style::default()
                .fg(Color::Indexed(c))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        }
    }

    /// Pane titles: bold orange.
    pub(super) fn title(self) -> Style {
        self.bold_fg(208)
    }

    pub(super) fn border(self) -> Style {
        Style::default()
    }

    pub(super) fn focus_border(self) -> Style {
        self.fg(6)
    }

    /// Solid fill background in indexed colour `c` (timeline cards).
    pub(super) fn fill(self, c: u8) -> Style {
        if self.colour {
            Style::default().bg(Color::Indexed(c))
        } else {
            Style::default()
        }
    }

    /// Black bold text on an indexed-colour fill (timeline card text).
    pub(super) fn fill_text(self, c: u8) -> Style {
        if self.colour {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Indexed(c))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        }
    }

    /// The active session-pane tab: black bold text on a cyan block.
    pub(super) fn tab_active(self) -> Style {
        self.fill_text(6)
    }

    /// An inactive session-pane tab: light text on a dark grey block.
    pub(super) fn tab_inactive(self) -> Style {
        if self.colour {
            Style::default()
                .fg(Color::Indexed(15))
                .bg(Color::Indexed(8))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        }
    }

    /// Title of the selected agent card: bold bright green.
    pub(super) fn selected_title(self) -> Style {
        if self.colour {
            Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().add_modifier(Modifier::BOLD)
        }
    }
}

/// Shows the feed until the user quits. The board is the starting view.
/// `notify` turns on desktop notifications for agents finishing.
pub fn run(feed: Feed, notify: bool) -> io::Result<()> {
    let mut terminal = ratatui::try_init()?;
    let mut app = App::new(feed, notify);
    app.load_cache();
    if !app.kitty {
        // Raw mode is on, so the terminal's reply is neither echoed nor line
        // buffered. Without Kitty the pictures fall back to half blocks.
        app.kitty = kitty::detect();
    }
    let mut kitty = kitty::Writer::new(app.kitty);
    app.refresh();
    let res = run_loop(&mut terminal, &mut app, &mut kitty);
    kitty.clear();
    ratatui::restore();
    res
}

fn run_loop(
    terminal: &mut ratatui::DefaultTerminal,
    app: &mut App,
    kitty: &mut kitty::Writer,
) -> io::Result<()> {
    let mut next_poll = Instant::now() + POLL_EVERY;
    let mut next_spin = Instant::now() + SPIN_EVERY;
    loop {
        if Instant::now() >= next_poll {
            app.refresh();
            next_poll = Instant::now() + POLL_EVERY;
        }
        if Instant::now() >= next_spin {
            app.spin = app.spin.wrapping_add(1);
            next_spin = Instant::now() + SPIN_EVERY;
        }
        terminal.draw(|frame| app.draw(frame))?;
        // Uploads only pictures not uploaded yet (new agents appear on poll).
        kitty.upload(&app.pics)?;
        kitty.place(&app.placements, &app.pics)?;

        let timeout = next_poll
            .min(next_spin)
            .saturating_duration_since(Instant::now());
        if event::poll(timeout)? {
            match event::read()? {
                Event::Key(key) if key.kind == KeyEventKind::Press => {
                    if app.on_key(key) {
                        return Ok(());
                    }
                }
                Event::Resize(_, _) => {
                    // The pictures must be placed again at the new positions.
                    kitty.forget();
                }
                _ => {}
            }
        }
    }
}

/// Which of the four sections currently has keyboard focus. Tab cycles
/// through them in declaration order; the focused section is full
/// brightness, the others dim. The conversation section (chat, earlier
/// sessions, session details) has no inner focus stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Focus {
    Agents,
    Conversation,
    Stats,
    Timeline,
}

impl Focus {
    fn next(self) -> Focus {
        match self {
            Focus::Agents => Focus::Conversation,
            Focus::Conversation => Focus::Stats,
            Focus::Stats => Focus::Timeline,
            Focus::Timeline => Focus::Agents,
        }
    }

    /// Reverse of [`Focus::next`], for Shift+Tab.
    fn prev(self) -> Focus {
        match self {
            Focus::Agents => Focus::Timeline,
            Focus::Conversation => Focus::Agents,
            Focus::Stats => Focus::Conversation,
            Focus::Timeline => Focus::Stats,
        }
    }
}

/// Which tab the session pane shows. `{`/`}` cycle between them; the
/// kanban board is the default, the conversation it replaces the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SessionTab {
    Kanban,
    Conversation,
}

impl SessionTab {
    fn next(self) -> SessionTab {
        match self {
            SessionTab::Kanban => SessionTab::Conversation,
            SessionTab::Conversation => SessionTab::Kanban,
        }
    }

    fn prev(self) -> SessionTab {
        self.next()
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            SessionTab::Kanban => "Kanban",
            SessionTab::Conversation => "Conversation",
        }
    }
}

/// The TUI's state: the feed, the folded agents, the selection and focus.
pub struct App {
    feed: Feed,
    agents: Vec<Agent>,
    sel: usize,
    /// Transcript path of the selected subagent row; None selects the
    /// agent's own card. The agent index is `sel` either way.
    sub_sel: Option<String>,
    err: Option<String>,
    focus: Focus,
    /// Messages scrolled back from the newest.
    chat_back: usize,
    /// Session detail rows scrolled past the top.
    sess_back: usize,
    /// Earlier transcripts of the selected agent's worktree, newest first.
    earlier: Vec<Earlier>,
    /// Index in `earlier` of the first row the history list shows.
    hist_back: usize,
    /// Path of the earlier session shown in the chat; None shows the agent's
    /// own session.
    hist_sel: Option<String>,
    /// The transcript named by `hist_sel`, loaded when it was selected.
    viewed: Option<Session>,
    /// Display label per earlier transcript path, read once per path.
    labels: HashMap<String, String>,
    /// Tab the session pane shows.
    tab: SessionTab,
    /// Kanban tickets across all projects, rebuilt per poll.
    tickets: Vec<kanban::Ticket>,
    /// Closed tombstones: agents seen live this run, then gone.
    closed: Vec<kanban::Ticket>,
    /// Earlier-session closures seeded into the cache at startup.
    seeded: Vec<kanban::Ticket>,
    /// Whether the cache has been written once this run (seeding).
    cache_seeded: bool,
    /// Consecutive polls each agent key has been missing (tombstone debounce).
    gone: HashMap<String, usize>,
    /// Last-seen agent per missing key, kept until its tombstone lands.
    gone_agents: HashMap<String, Agent>,
    /// Kanban cache file (closed tombstones); None disables persistence.
    cache_path: Option<std::path::PathBuf>,
    /// Selected kanban ticket by identity; selection follows the ticket.
    kanban_sel: Option<String>,
    /// A closed ticket opened in the conversation tab, loaded on open.
    opened: Option<Session>,
    /// Whether the chat shows tool results (toggled by `t`).
    show_tools: bool,
    /// Whether inactive (done/idle) subagents show in the agents pane
    /// (toggled by `a`); off by default so a busy session stays readable.
    show_inactive: bool,
    /// Whether an agent finishing sends a desktop notification
    /// (`-notify` flag, toggled by `n`); off by default.
    notify: bool,
    /// Working-spinner frame counter, advanced every SPIN_EVERY.
    spin: usize,
    /// Generated pictures, cached by dir name; grows as new agents appear.
    pics: Vec<Avatar>,
    id_base: u32,
    kitty: bool,
    styles: Styles,
    placements: Vec<Placement>,
}

impl App {
    /// A board view over `feed`, listing earlier sessions through the
    /// selected agent's source. Pictures are generated on demand in
    /// [`Self::draw`] and cached in `pics`.
    pub fn new(feed: Feed, notify: bool) -> App {
        App {
            feed,
            agents: Vec::new(),
            sel: 0,
            sub_sel: None,
            err: None,
            focus: Focus::Agents,
            chat_back: 0,
            sess_back: 0,
            earlier: Vec::new(),
            hist_back: 0,
            hist_sel: None,
            viewed: None,
            labels: HashMap::new(),
            tab: SessionTab::Kanban,
            tickets: Vec::new(),
            closed: Vec::new(),
            seeded: Vec::new(),
            cache_seeded: false,
            gone: HashMap::new(),
            gone_agents: HashMap::new(),
            cache_path: cache::default_path(),
            kanban_sel: None,
            opened: None,
            show_tools: false,
            show_inactive: false,
            notify,
            spin: 0,
            pics: Vec::new(),
            id_base: avatar::id_base(),
            kitty: kitty::use_kitty(),
            styles: Styles::new(colour_enabled()),
            placements: Vec::new(),
        }
    }

    /// The avatar placements of the last drawn frame.
    pub fn placements(&self) -> &[Placement] {
        &self.placements
    }

    /// Polls the feed once and folds the live sessions into agents.
    pub fn refresh(&mut self) {
        let polled = match self.feed.poll() {
            Ok(()) => {
                self.err = None;
                true
            }
            Err(e) => {
                self.err = Some(e.to_string());
                false
            }
        };
        let now = SystemTime::now();
        let mut agents = model::fold(self.feed.live(), now);
        let subs = self.feed.subs().clone();
        for ag in &mut agents {
            ag.subs = model::tree(&ag.session, &subs, now);
        }
        // Selection follows the agent, not its row: a poll may insert,
        // remove or (across restarts of a scan) reorder agents, and the
        // index alone would silently select a different agent.
        let prev_key = self.agents.get(self.sel).map(|a| a.key.clone());
        let prev_sel = self.sel;
        let ordered = order_agents(agents);
        if self.notify && polled {
            for notice in notify::transitions(&self.agents, &ordered) {
                notify::send(&notice);
            }
        }
        self.note_gone(&ordered, polled, now);
        self.agents = ordered;
        self.sel = restored_sel(prev_key.as_deref(), prev_sel, &self.agents);
        // A selected subagent may have exited the feed since the last poll.
        if let Some(p) = &self.sub_sel {
            let gone = self
                .agents
                .get(self.sel)
                .is_none_or(|a| Self::find_sub(&a.subs, p).is_none());
            if gone {
                self.sub_sel = None;
            }
        }
        self.earlier = match self.agents.get(self.sel) {
            Some(ag) => self.feed.earlier(ag.kind, &ag.cwd, &ag.session.path),
            None => Vec::new(),
        };
        if self.sel_index().is_none() {
            self.hist_sel = None;
            self.viewed = None;
        }
        self.scroll_history(0);
        self.reveal_selected();
        self.ensure_labels();
        self.rebuild_tickets();
    }

    /// Tombstones for agents missing from this poll: an agent counts gone
    /// only after [`kanban::GONE_POLLS`] consecutive successful polls, so a
    /// transient scan miss does not close its card. A revived agent drops
    /// its tombstone and its gone count.
    fn note_gone(&mut self, next: &[Agent], polled: bool, now: SystemTime) {
        if !polled {
            return;
        }
        let before = self.closed.clone();
        let live_keys: std::collections::HashSet<&str> =
            next.iter().map(|a| a.key.as_str()).collect();
        self.closed.retain(|t| !live_keys.contains(t.key.as_str()));
        for key in next.iter().map(|a| a.key.clone()) {
            self.gone.remove(&key);
            self.gone_agents.remove(&key);
        }
        // Candidates: agents in the previous poll, plus keys already
        // counting misses (no longer in it) with their last-seen snapshot.
        let mut candidates: Vec<Agent> = self
            .agents
            .iter()
            .filter(|a| !live_keys.contains(a.key.as_str()))
            .cloned()
            .collect();
        for (key, ag) in &self.gone_agents {
            if !candidates.iter().any(|a| &a.key == key) {
                candidates.push(ag.clone());
            }
        }
        for prev in candidates {
            // An idle agent never held a ticket, so it leaves none behind
            // (its transcript still backfills Closed as an earlier session).
            if prev.state == crate::status::State::Idle {
                self.gone.remove(&prev.key);
                self.gone_agents.remove(&prev.key);
                continue;
            }
            let misses = self.gone.entry(prev.key.clone()).or_insert(0);
            *misses += 1;
            self.gone_agents.insert(prev.key.clone(), prev.clone());
            if *misses >= kanban::GONE_POLLS {
                if !self.closed.iter().any(|t| t.key == prev.key) {
                    self.closed.push(kanban::Ticket::tombstone(&prev, now));
                }
                self.gone.remove(&prev.key);
                self.gone_agents.remove(&prev.key);
            }
        }
        if self.closed != before {
            self.save_cache();
        }
    }

    /// Loads persisted closed tickets from the cache file, if any:
    /// tombstones (agent key set) and seeded earlier closures (no key).
    pub fn load_cache(&mut self) {
        if let Some(p) = &self.cache_path {
            let loaded = cache::load(p);
            self.closed = loaded
                .iter()
                .filter(|t| !t.key.is_empty())
                .cloned()
                .collect();
            self.seeded = loaded.into_iter().filter(|t| t.key.is_empty()).collect();
        }
    }

    /// Persists closed tickets (tombstones + seeded) to the cache file.
    /// Failures are silent: the cache is best-effort and must never break
    /// the board.
    fn save_cache(&self) {
        if let Some(p) = &self.cache_path {
            let all: Vec<kanban::Ticket> = self
                .closed
                .iter()
                .chain(self.seeded.iter())
                .cloned()
                .collect();
            let _ = cache::store(p, &all);
        }
    }

    /// Seeds the cache from the current board: earlier-session Closed
    /// tickets (no agent key) join the persisted set, and the file is
    /// written once even when empty, so its existence proves the path.
    fn seed_cache(&mut self) {
        let mut merged = self.seeded.clone();
        for t in self
            .tickets
            .iter()
            .filter(|t| t.status == kanban::Status::Closed && t.key.is_empty())
        {
            match merged.iter_mut().find(|e| e.id == t.id) {
                Some(e) => {
                    if e.title != t.title {
                        e.title = t.title.clone();
                    }
                }
                None => merged.push(t.clone()),
            }
        }
        merged.sort_by_key(|t| std::cmp::Reverse(t.started));
        merged.truncate(cache::MAX_TICKETS);
        let changed = merged != self.seeded;
        self.seeded = merged;
        if changed || !self.cache_seeded {
            self.save_cache();
        }
        self.cache_seeded = true;
    }

    /// Rebuilds the kanban board across all projects, mirroring the
    /// agents pane: every live agent in pane order, all tombstones, and
    /// earlier sessions backfilled per distinct (kind, cwd). The board
    /// selection follows its ticket by identity.
    fn rebuild_tickets(&mut self) {
        let Some(sel_ag) = self.agents.get(self.sel) else {
            // Nothing live: show the newest cached closures across projects.
            let mut t = self.closed.clone();
            t.extend(self.seeded.iter().cloned());
            t.sort_by_key(|t| std::cmp::Reverse(t.closed_at));
            t.truncate(kanban::CLOSED_PER_PROJECT);
            self.tickets = t;
            let keep = self
                .kanban_sel
                .as_deref()
                .is_some_and(|id| self.tickets.iter().any(|t| t.id == id));
            if !keep {
                self.kanban_sel = self.tickets.first().map(|t| t.id.clone());
            }
            self.seed_cache();
            return;
        };
        let live: Vec<Agent> = self.agents.clone();
        let mut seen: Vec<(crate::source::Kind, String)> = Vec::new();
        let mut earlier: Vec<kanban::Ticket> = Vec::new();
        for ag in &live {
            if seen.contains(&(ag.kind, ag.cwd.clone())) {
                continue;
            }
            seen.push((ag.kind, ag.cwd.clone()));
            let project = kanban::project_of(ag);
            for e in self
                .feed
                .earlier(ag.kind, &ag.cwd, "")
                .into_iter()
                .take(kanban::EARLIER_PER_WORKTREE)
            {
                let mut t = kanban::Ticket::from_earlier(ag.kind, &ag.name, &ag.cwd, &project, &e);
                if let Some(label) = self.labels.get(&e.path) {
                    if !label.is_empty() {
                        t.title = label.clone();
                    }
                }
                earlier.push(t);
            }
        }
        // Seeded closures backfill after fresh earlier sessions (labels win).
        earlier.extend(self.seeded.iter().cloned());
        self.tickets = kanban::build_all(&live, &self.closed, &earlier);
        let keep = self
            .kanban_sel
            .as_deref()
            .is_some_and(|id| self.tickets.iter().any(|t| t.id == id));
        if !keep {
            let ag_ticket = kanban::Ticket::from_agent(sel_ag).id;
            self.kanban_sel = if self.tickets.iter().any(|t| t.id == ag_ticket) {
                Some(ag_ticket)
            } else {
                self.tickets.first().map(|t| t.id.clone())
            };
        }
        self.seed_cache();
    }

    /// Loads one closed ticket's display label (reading its whole
    /// transcript), caching it and applying it to the board, tombstone
    /// (`closed`) and seeded copies — the tombstone copies matter, as
    /// every rebuild re-clones them. Returns true when a persisted
    /// title improved (persist it).
    fn load_ticket_label(&mut self, id: &str, kind: crate::source::Kind, path: &str) -> bool {
        let label = self.feed.label(kind, Path::new(path));
        self.labels.insert(path.to_string(), label.clone());
        if label.is_empty() {
            return false;
        }
        for t in self.tickets.iter_mut().filter(|t| t.id == id) {
            t.title = label.clone();
        }
        let mut changed = false;
        for t in self
            .closed
            .iter_mut()
            .chain(self.seeded.iter_mut())
            .filter(|t| t.id == id)
        {
            if t.title != label {
                t.title = label.clone();
                changed = true;
            }
        }
        changed
    }

    /// Loads the selected closed ticket's display label once, when its
    /// card is first selected (labels read the whole transcript).
    fn ensure_kanban_label(&mut self) {
        let Some(id) = self.kanban_sel.clone() else {
            return;
        };
        let Some(t) = self.tickets.iter().find(|t| t.id == id) else {
            return;
        };
        if t.status != kanban::Status::Closed
            || t.path.is_empty()
            || self.labels.contains_key(&t.path)
        {
            return;
        }
        let (kind, path) = (t.kind, t.path.clone());
        if self.load_ticket_label(&id, kind, &path) {
            self.save_cache();
        }
    }

    /// Loads labels for closed cards in board order, a bounded batch per
    /// draw, so the Closed column fills in real titles instead of raw
    /// session-id stubs. Each label is read once per path per run.
    fn ensure_kanban_labels(&mut self) {
        const BUDGET: usize = 8;
        let pending: Vec<(String, crate::source::Kind, String)> = self
            .tickets
            .iter()
            .filter(|t| {
                t.status == kanban::Status::Closed
                    && !t.path.is_empty()
                    && !self.labels.contains_key(&t.path)
            })
            .map(|t| (t.id.clone(), t.kind, t.path.clone()))
            .collect();
        let mut changed = false;
        for (id, kind, path) in pending.into_iter().take(BUDGET) {
            changed |= self.load_ticket_label(&id, kind, &path);
        }
        if changed {
            self.save_cache();
        }
    }

    /// `find_sub` for the view layer.
    pub(super) fn find_sub_pub<'a>(
        subs: &'a [crate::model::Sub],
        path: &str,
    ) -> Option<&'a crate::model::Sub> {
        Self::find_sub(subs, path)
    }

    /// The agent's subagent with transcript `path`, searching the whole
    /// subtree. None when no subagent has that path.
    fn find_sub<'a>(subs: &'a [crate::model::Sub], path: &str) -> Option<&'a crate::model::Sub> {
        for s in subs {
            if s.session.path == path {
                return Some(s);
            }
            if let Some(f) = Self::find_sub(&s.subs, path) {
                return Some(f);
            }
        }
        None
    }

    /// Flat visible rows for navigation: one `(agent, sub_path)` per card
    /// and per visible subagent row, in pane order. Sub rows follow the same
    /// visibility rule as the view (`show_inactive` hides done/idle).
    pub(super) fn flat_rows(&self) -> Vec<(usize, Option<String>)> {
        fn push(
            out: &mut Vec<(usize, Option<String>)>,
            agent: usize,
            subs: &[crate::model::Sub],
            show: bool,
        ) {
            for s in subs {
                if show
                    || matches!(
                        s.state,
                        crate::status::State::Working | crate::status::State::Waiting
                    )
                {
                    out.push((agent, Some(s.session.path.clone())));
                }
                push(out, agent, &s.subs, show);
            }
        }
        let mut rows = Vec::new();
        for (i, ag) in self.agents.iter().enumerate() {
            rows.push((i, None));
            push(&mut rows, i, &ag.subs, self.show_inactive);
        }
        rows
    }

    /// Index in `flat_rows` of the current selection; falls back to the
    /// agent's card row.
    fn sel_row(&self) -> usize {
        let rows = self.flat_rows();
        rows.iter()
            .position(|(a, p)| *a == self.sel && p == &self.sub_sel)
            .unwrap_or_else(|| {
                rows.iter()
                    .position(|(a, p)| *a == self.sel && p.is_none())
                    .unwrap_or(0)
            })
    }

    /// The transcript the chat pane shows: the selected earlier session,
    /// else the selected subagent's, else the selected agent's own. Needs
    /// at least one agent.
    fn conversation(&self) -> &Session {
        if let Some(s) = &self.opened {
            return s;
        }
        if let Some(s) = &self.viewed {
            return s;
        }
        if let Some(p) = &self.sub_sel {
            if let Some(sub) = Self::find_sub(&self.agents[self.sel].subs, p) {
                return &sub.session;
            }
        }
        &self.agents[self.sel].session
    }

    /// Index in `earlier` of the selected earlier session.
    fn sel_index(&self) -> Option<usize> {
        let path = self.hist_sel.as_deref()?;
        self.earlier.iter().position(|e| e.path == path)
    }

    /// Reads the labels of the rows the history list shows, once per path.
    fn ensure_labels(&mut self) {
        // Earlier entries belong to the selected agent's source.
        let Some(kind) = self.agents.get(self.sel).map(|a| a.kind) else {
            return;
        };
        let end = (self.hist_back + HIST_VISIBLE).min(self.earlier.len());
        for e in &self.earlier[self.hist_back.min(end)..end] {
            if !self.labels.contains_key(&e.path) {
                let label = self.feed.label(kind, Path::new(&e.path));
                self.labels.insert(e.path.clone(), label);
            }
        }
    }

    /// Handles a key press. Returns true when the user asked to quit.
    pub fn on_key(&mut self, key: KeyEvent) -> bool {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return true;
        }
        let plain = key.modifiers.is_empty();
        // `{` and `}` are Shift chords on many layouts, so only Ctrl/Alt exclude them.
        let typed = !key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match key.code {
            KeyCode::Char('{') if typed => self.tab = self.tab.prev(),
            KeyCode::Char('}') if typed => self.tab = self.tab.next(),
            KeyCode::Char('[') if typed => self.step_history(-1),
            KeyCode::Char(']') if typed => self.step_history(1),
            KeyCode::Enter if plain && self.kanban_active() => self.open_ticket(),
            KeyCode::Char('q') if plain => return true,
            KeyCode::Tab if plain => {
                self.focus = self.focus.next();
            }
            KeyCode::BackTab => {
                self.focus = self.focus.prev();
            }
            KeyCode::Char('c') if plain => {
                self.focus = if self.focus == Focus::Conversation {
                    Focus::Agents
                } else {
                    Focus::Conversation
                };
            }
            KeyCode::Esc if plain => self.focus = Focus::Agents,
            KeyCode::Char('t') if plain => self.show_tools = !self.show_tools,
            KeyCode::Char('a') if plain => self.show_inactive = !self.show_inactive,
            KeyCode::Char('n') if plain => self.notify = !self.notify,
            KeyCode::Up if plain => self.up_or_scroll(),
            KeyCode::Char('k') if plain => self.up_or_scroll(),
            KeyCode::Down if plain => self.down_or_scroll(),
            KeyCode::Char('j') if plain => self.down_or_scroll(),
            KeyCode::Left if plain => self.left_or_move(),
            KeyCode::Char('h') if plain => self.left_or_move(),
            KeyCode::Right if plain => self.right_or_move(),
            KeyCode::Char('l') if plain => self.right_or_move(),
            _ => {}
        }
        false
    }

    /// Whether the kanban tab has focus: arrows then walk its cards.
    fn kanban_active(&self) -> bool {
        self.focus == Focus::Conversation && self.tab == SessionTab::Kanban
    }

    /// Up: walks the kanban cards, scrolls the conversation chat back
    /// when Conversation has focus, or moves the selection up when
    /// Agents, Stats or Timeline has focus. (Earlier sessions step via
    /// `[`/`]`.)
    fn up_or_scroll(&mut self) {
        if self.kanban_active() {
            self.kanban_move(0, -1);
        } else {
            match self.focus {
                Focus::Conversation => self.scroll(1),
                _ => self.move_sel(0, -1),
            }
        }
    }

    /// Down: the forward counterpart of [`Self::up_or_scroll`].
    fn down_or_scroll(&mut self) {
        if self.kanban_active() {
            self.kanban_move(0, 1);
        } else {
            match self.focus {
                Focus::Conversation => self.scroll(-1),
                _ => self.move_sel(0, 1),
            }
        }
    }

    fn left_or_move(&mut self) {
        if self.kanban_active() {
            self.kanban_move(-1, 0);
        } else {
            self.move_sel(-1, 0);
        }
    }

    fn right_or_move(&mut self) {
        if self.kanban_active() {
            self.kanban_move(1, 0);
        } else {
            self.move_sel(1, 0);
        }
    }

    /// Moves the kanban selection: `dr` within a column, `dc` across
    /// columns keeping the row (clamped). Selection is by ticket identity.
    fn kanban_move(&mut self, dc: isize, dr: isize) {
        let cols = kanban::columns(&self.tickets);
        let cur = self.kanban_sel.as_deref().and_then(|id| {
            cols.iter()
                .enumerate()
                .find_map(|(c, col)| col.iter().position(|t| t.id == id).map(|r| (c, r)))
        });
        let Some((col, row)) = cur else {
            self.kanban_sel = self.tickets.first().map(|t| t.id.clone());
            return;
        };
        // Step across columns, skipping empty ones; stay put if none has cards.
        let mut target = col as isize + dc;
        while (0..cols.len() as isize).contains(&target) && cols[target as usize].is_empty() {
            target += dc;
        }
        let target = if (0..cols.len() as isize).contains(&target) {
            target as usize
        } else {
            col
        };
        let nrow = clamp(row as isize + dr, cols[target].len());
        self.kanban_sel = Some(cols[target][nrow].id.clone());
    }

    /// Opens the selected ticket in the Conversation tab: a live ticket
    /// selects its agent; a closed one loads its transcript.
    fn open_ticket(&mut self) {
        let Some(id) = self.kanban_sel.clone() else {
            return;
        };
        let Some(t) = self.tickets.iter().find(|t| t.id == id).cloned() else {
            return;
        };
        if !t.key.is_empty() {
            if let Some(i) = self.agents.iter().position(|a| a.key == t.key) {
                self.sel = i;
                self.sub_sel = None;
                self.hist_sel = None;
                self.viewed = None;
                self.opened = None;
                self.chat_back = 0;
                self.tab = SessionTab::Conversation;
                return;
            }
        }
        if !t.path.is_empty() {
            match self.feed.load(t.kind, Path::new(&t.path)) {
                Ok(s) => {
                    self.opened = Some(s);
                    self.viewed = None;
                    self.hist_sel = None;
                    self.chat_back = 0;
                    self.tab = SessionTab::Conversation;
                }
                Err(e) => self.err = Some(format!("{}: {e}", t.path)),
            }
        }
    }

    /// Scrolls the earlier-sessions list by `dir` rows; the window never
    /// runs past the last session.
    fn scroll_history(&mut self, dir: isize) {
        let last_start = self.earlier.len().saturating_sub(HIST_VISIBLE);
        self.hist_back = clamp(self.hist_back as isize + dir, last_start + 1);
        self.ensure_labels();
    }

    /// Moves the earlier-session selection by `dir`. From the live session
    /// `}` enters the list at its newest entry; `{` from the newest entry
    /// returns to the live session.
    fn step_history(&mut self, dir: isize) {
        if self.earlier.is_empty() {
            return;
        }
        let next = match (self.sel_index(), dir) {
            (None, d) if d > 0 => Some(0),
            (None, _) => None,
            (Some(0), d) if d < 0 => None,
            (Some(i), d) => Some(clamp(i as isize + d, self.earlier.len())),
        };
        self.select_earlier(next);
    }

    /// Shows the earlier session at `idx` in the chat (None: the live one).
    fn select_earlier(&mut self, idx: Option<usize>) {
        let path = idx.map(|i| self.earlier[i].path.clone());
        if path == self.hist_sel {
            return;
        }
        let kind = self.agents.get(self.sel).map(|a| a.kind);
        self.viewed = match (&path, kind) {
            (Some(p), Some(kind)) => match self.feed.load(kind, Path::new(p)) {
                Ok(s) => Some(s),
                Err(e) => {
                    self.err = Some(format!("{p}: {e}"));
                    None
                }
            },
            _ => None,
        };
        self.hist_sel = path;
        self.opened = None;
        self.chat_back = 0;
        self.reveal_selected();
        self.ensure_labels();
    }

    /// Scrolls the history window so the selected earlier session is on it.
    fn reveal_selected(&mut self) {
        if let Some(i) = self.sel_index() {
            if i < self.hist_back {
                self.hist_back = i;
            } else if i >= self.hist_back + HIST_VISIBLE {
                self.hist_back = i + 1 - HIST_VISIBLE;
            }
        }
    }

    /// Generates (once) the picture of every current agent's worktree dir
    /// and subagent name (mini avatars under the cards are keyed by spawn
    /// name).
    fn ensure_pics(&mut self) {
        fn sub_names(subs: &[crate::model::Sub], out: &mut Vec<String>) {
            for s in subs {
                out.push(s.name.clone());
                sub_names(&s.subs, out);
            }
        }
        let mut dirs: Vec<String> = self.agents.iter().map(|a| a.dir().to_string()).collect();
        for ag in &self.agents {
            sub_names(&ag.subs, &mut dirs);
        }
        // Kanban card avatars are keyed alike, including tickets whose
        // agent is no longer live (tombstones, earlier sessions).
        dirs.extend(
            self.tickets
                .iter()
                .map(|t| crate::source::base(&t.cwd).to_string()),
        );
        for dir in dirs {
            if !self.pics.iter().any(|p| p.name == dir) {
                let id = (self.id_base << 24) | (self.pics.len() as u32 + 1);
                self.pics.push(avatar::generate(&dir, id));
            }
        }
        // Vendor icons before agent names and on kanban cards, one picture
        // per kind present among live agents or tickets (a tombstone's
        // kind may have no live agent left).
        let mut kinds: Vec<crate::source::Kind> = Vec::new();
        for kind in self
            .agents
            .iter()
            .map(|a| a.kind)
            .chain(self.tickets.iter().map(|t| t.kind))
        {
            if !kinds.contains(&kind) {
                kinds.push(kind);
            }
        }
        for kind in kinds {
            let name = icon::name(kind);
            if !self.pics.iter().any(|p| p.name == name) {
                let id = (self.id_base << 24) | (self.pics.len() as u32 + 1);
                self.pics.push(icon::generate(kind, id));
            }
        }
    }

    /// Draws the current view into `frame`.
    pub fn draw(&mut self, frame: &mut Frame) {
        self.ensure_pics();
        self.ensure_kanban_label();
        self.ensure_kanban_labels();
        let placements = view::render(self, frame);
        self.placements = placements;
        if !self.kitty {
            let area = frame.area();
            frame.render_widget(
                avatar::HalfBlocks {
                    placements: &self.placements,
                    pics: &self.pics,
                },
                area,
            );
        }
    }

    /// Whether the chat leaves `r` out: tool results while tools are hidden.
    pub(super) fn hides_in_chat(&self, r: &Record) -> bool {
        !self.show_tools && r.role == "toolResult"
    }

    /// Moves the chat back (dir > 0, older messages) or forward (dir < 0)
    /// within the selected session's messages. Hidden messages are stepped
    /// over, so each press moves the chat by a shown message.
    fn scroll(&mut self, dir: isize) {
        if self.agents.is_empty() {
            return;
        }
        let recs = &self.conversation().records;
        let last = recs.len() as isize - 1;
        // chat_back k makes recs[last - k] the newest message in view.
        let mut back = self.chat_back as isize + dir;
        while (0..=last).contains(&back) && self.hides_in_chat(&recs[(last - back) as usize]) {
            back += dir;
        }
        self.chat_back = clamp(back, recs.len());
    }

    /// Shifts the selection by one visible row (vertical keys, or horizontal
    /// keys when the view has no columns): cards and their subagent rows in
    /// pane order. A new selection shows the newest messages again and
    /// drops any earlier-session view.
    fn move_sel(&mut self, dc: isize, dr: isize) {
        let delta = if dr != 0 { dr } else { dc };
        if delta == 0 || self.agents.is_empty() {
            return;
        }
        let rows = self.flat_rows();
        if rows.is_empty() {
            return;
        }
        let cur = self.sel_row();
        let next = clamp(cur as isize + delta, rows.len());
        if next != cur {
            self.chat_back = 0;
            self.sess_back = 0;
            self.hist_back = 0;
            self.hist_sel = None;
            self.viewed = None;
            self.opened = None;
            self.sel = rows[next].0;
            self.sub_sel = rows[next].1.clone();
        }
    }
}

/// Agents in agents-pane order: a running master checkout's card first,
/// its linked worktrees' cards right after it, everything else in feed
/// order. This is the order `tui::view::agent_cards` draws, so storing it
/// here keeps keyboard navigation (`flat_rows`) and the timeline lanes
/// walking the rows the user sees, top to bottom. Re-running it is a
/// no-op. When several agents share one master checkout, only the first
/// carries the worktrees.
fn order_agents(agents: Vec<Agent>) -> Vec<Agent> {
    let masters: std::collections::HashSet<&str> = agents
        .iter()
        .filter(|ag| ag.is_master())
        .filter_map(|ag| ag.master())
        .collect();
    let under_master =
        |ag: &Agent| !ag.is_master() && ag.master().is_some_and(|m| masters.contains(m));
    let mut order: Vec<usize> = Vec::with_capacity(agents.len());
    let mut carried: std::collections::HashSet<&str> = std::collections::HashSet::new();
    for (idx, ag) in agents.iter().enumerate() {
        if under_master(ag) {
            continue;
        }
        order.push(idx);
        if ag.is_master() {
            if let Some(main) = ag.master() {
                if carried.insert(main) {
                    order.extend(
                        agents
                            .iter()
                            .enumerate()
                            .filter(|(_, o)| !o.is_master() && o.master() == ag.master())
                            .map(|(i, _)| i),
                    );
                }
            }
        }
    }
    debug_assert_eq!(order.len(), agents.len());
    let mut slots: Vec<Option<Agent>> = agents.into_iter().map(Some).collect();
    order
        .into_iter()
        .map(|i| slots[i].take().expect("each agent once"))
        .collect()
}

/// Index of the agent with `prev_key` in the new list; when it is gone (or
/// never existed), the old index clamped into the new list, so the agent
/// that slid into its place takes over the selection.
fn restored_sel(prev_key: Option<&str>, prev_sel: usize, agents: &[Agent]) -> usize {
    if let Some(key) = prev_key {
        if let Some(i) = agents.iter().position(|a| a.key == key) {
            return i;
        }
    }
    clamp(prev_sel as isize, agents.len())
}

/// Keeps index `i` in 0..n, 0 when n is 0.
fn clamp(i: isize, n: usize) -> usize {
    if n == 0 || i < 0 {
        0
    } else if i as usize >= n {
        n - 1
    } else {
        i as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::State;
    use crate::transcript::{Record, Session};
    use chrono::{TimeZone, Utc};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    /// A feed over an empty omp source: live scan finds nothing in tests.
    fn test_feed() -> Feed {
        Feed::new(vec![Box::new(crate::sources::Omp::new("/proc", "", ""))])
    }

    fn agent(name: &str, key: &str, pid: u32, cwd: &str, state: State) -> Agent {
        Agent {
            kind: crate::source::Kind::Omp,
            key: key.into(),
            pid,
            cwd: cwd.into(),
            name: name.into(),
            model: String::new(),
            state,
            session: Session::default(),
            subs: Vec::new(),
            checkout: None,
        }
    }

    /// A board of three sessions, one per worktree dir that has an avatar.
    fn board_app() -> App {
        let mut app = App::new(test_feed(), false);
        app.cache_path = None;
        app.agents = vec![
            agent("Review mveek", "s1", 1, "/app/x/mveek", State::Working),
            agent("Review jon", "s2", 2, "/app/x/jon", State::Waiting),
            agent("Review lili", "s3", 3, "/app/x/lili", State::Idle),
        ];
        app.styles = Styles::new(true);
        app.kitty = false;
        app
    }

    #[test]
    fn restored_sel_follows_the_agent_when_rows_move() {
        let agents = vec![
            agent("new", "s0", 0, "/app/x/new", State::Working),
            agent("Review jon", "s2", 2, "/app/x/jon", State::Waiting),
            agent("Review mveek", "s1", 1, "/app/x/mveek", State::Working),
        ];
        // s1 was selected at row 0; an insert and a reorder moved it to row 2.
        assert_eq!(restored_sel(Some("s1"), 0, &agents), 2);
        // Selected agent exited: clamped old index takes over.
        assert_eq!(restored_sel(Some("gone"), 1, &agents), 1);
        assert_eq!(restored_sel(Some("gone"), 9, &agents), 2);
        assert_eq!(restored_sel(None, 9, &agents), 2);
        assert_eq!(restored_sel(Some("s1"), 0, &[]), 0);
    }

    #[test]
    fn order_agents_puts_master_and_worktrees_in_pane_order() {
        // Feed (pid) order from the reported cast: a worktree of the
        // running master first, then the master, then an unrelated
        // agent, then the master's other worktrees.
        let ag = |name: &str, key: &str, cwd: &str, checkout: Option<crate::checkout::Checkout>| {
            let mut a = agent(name, key, 0, cwd, State::Idle);
            a.checkout = checkout;
            a
        };
        let master = crate::checkout::Checkout {
            top: "/app/mveek".into(),
            main: "/app/mveek".into(),
        };
        let kid = |dir: &str| {
            Some(crate::checkout::Checkout {
                top: format!("/app/mveek/worktree/{dir}"),
                main: "/app/mveek".into(),
            })
        };
        let feed_order = vec![
            ag("jon", "jon", "/app/mveek/worktree/jon", kid("jon")),
            ag("mveek", "mveek", "/app/mveek", Some(master)),
            ag("go-teams", "go-teams", "/app/go-teams/go-teams", None),
            ag("lili", "lili", "/app/mveek/worktree/lili", kid("lili")),
            ag("david", "david", "/app/mveek/worktree/david", kid("david")),
        ];
        let ordered = order_agents(feed_order);
        let keys: Vec<&str> = ordered.iter().map(|a| a.key.as_str()).collect();
        assert_eq!(keys, vec!["mveek", "jon", "lili", "david", "go-teams"]);
        // Idempotent: pane order fed back in stays put.
        let again: Vec<String> = order_agents(ordered.clone())
            .iter()
            .map(|a| a.key.clone())
            .collect();
        assert_eq!(
            again,
            keys.iter().map(|s| s.to_string()).collect::<Vec<_>>()
        );
        // Down walks the pane top to bottom.
        let mut app = App::new(test_feed(), false);
        app.agents = ordered;
        app.sel = 0;
        for want in ["jon", "lili", "david", "go-teams", "go-teams"] {
            app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
            assert_eq!(app.agents[app.sel].key, want);
        }
        for want in ["david", "lili", "jon", "mveek", "mveek"] {
            app.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
            assert_eq!(app.agents[app.sel].key, want);
        }
    }

    /// Draws the app into an off-screen terminal and returns its buffer.
    fn render_buffer(app: &mut App, w: u16, h: u16) -> ratatui::buffer::Buffer {
        let backend = TestBackend::new(w, h);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        terminal.backend().buffer().clone()
    }

    /// Draws the app into an off-screen terminal and returns its text lines.
    fn render(app: &mut App, w: u16, h: u16) -> Vec<String> {
        let buf = render_buffer(app, w, h);
        (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf.cell((x, y)).map(|c| c.symbol()).unwrap_or(" "))
                    .collect::<String>()
            })
            .collect()
    }

    /// The index of the first line whose text contains `sub`.
    fn line_of(lines: &[String], sub: &str) -> Option<usize> {
        lines.iter().position(|l| l.contains(sub))
    }

    /// The index of the first agent-card line containing `sub`. The check looks
    /// only at the agents-pane segment, not the chat/session text on the row.
    fn card_line_of(lines: &[String], sub: &str) -> Option<usize> {
        // Only the agents-pane segment of the line (the first 60 cells at the
        // 120-wide test size; 80 at 200), not the chat/session text sharing
        // the row.
        let w = lines.first().map(|l| l.chars().count()).unwrap_or(60);
        let seg = if w >= 200 { 84 } else { 60 };
        lines
            .iter()
            .position(|l| l.chars().take(seg).collect::<String>().contains(sub))
    }

    /// Whether `placements` has `name`'s picture at (col, row) in a cols x rows block.
    fn has_avatar(
        placements: &[Placement],
        name: &str,
        col: u16,
        row: u16,
        cols: u16,
        rows: u16,
    ) -> bool {
        placements.iter().any(|p| {
            p.name == name && p.col == col && p.row == row && p.cols == cols && p.rows == rows
        })
    }

    #[test]
    fn timeline_lanes_get_vendor_icons_too() {
        let mut app = board_app();
        let t = Utc
            .with_ymd_and_hms(2026, 12, 24, 0, 1, 0)
            .unwrap()
            .fixed_offset();
        for ag in &mut app.agents {
            ag.session.records = std::rc::Rc::new(vec![Record {
                time: Some(t),
                role: "user".into(),
                text: "hi".into(),
            }]);
            ag.session.modified = Some(SystemTime::now());
        }
        let _ = render_buffer(&mut app, 160, 40);
        // Three card icons (top) + three lane icons (bottom timeline).
        let icons: Vec<_> = app
            .placements
            .iter()
            .filter(|p| p.name == "icon:omp")
            .collect();
        assert_eq!(icons.len(), 6);
        let lane_icons: Vec<_> = icons.iter().filter(|p| p.row > 20).collect();
        assert_eq!(lane_icons.len(), 3);
        // Lane icons sit in the timeline gutter, left of the plot.
        assert!(lane_icons.iter().all(|p| p.cols == 2 && p.rows == 1));
    }

    #[test]
    fn subagents_render_as_a_tree() {
        use crate::model::Sub;
        let sub = |name: &str, subs: Vec<Sub>| Sub {
            name: name.into(),
            state: State::Working,
            model: String::new(),
            subs,
            session: Session::default(),
        };
        let mut app = board_app();
        app.agents[0].subs = vec![
            sub("AlphaSub", vec![sub("AlphaChild", Vec::new())]),
            sub("BetaSub", Vec::new()),
        ];
        let lines = render(&mut app, 200, 40);
        let line = |name: &str| {
            let i = card_line_of(&lines, name).unwrap_or_else(|| panic!("{name} row: {lines:?}"));
            &lines[i]
        };
        let line_a = line("AlphaSub").clone();
        let line_child = line("AlphaChild").clone();
        let line_b = line("BetaSub").clone();
        // Non-last siblings branch with ┣, the last with ┗; the child's row
        // keeps the level-0 rule running past AlphaSub.
        assert!(line_a.contains('┣'), "{line_a}");
        assert!(line_b.contains('┗'), "{line_b}");
        assert!(line_child.contains('┃'), "{line_child}");
        assert!(line_child.contains('┗'), "{line_child}");
        // The branch stub leads into the mini avatar, before the name.
        assert!(line_a.find('┣').unwrap() < line_a.find("AlphaSub").unwrap());
    }

    #[test]
    fn vendor_icon_sits_before_the_name() {
        let mut app = board_app();
        app.agents[0].kind = crate::source::Kind::Claude;
        let _ = render_buffer(&mut app, 120, 40);
        let icon = app
            .placements
            .iter()
            .find(|p| p.name == "icon:claude")
            .expect("claude icon placed");
        assert_eq!((icon.cols, icon.rows), (2, 1));
        // Immediately right of the first card's avatar, on its name row.
        let avatar = app
            .placements
            .iter()
            .find(|p| p.name == app.agents[0].dir())
            .expect("avatar placed");
        assert_eq!(icon.row, avatar.row);
        assert_eq!(icon.col, avatar.col + 5);
        // The omp icon is placed for the remaining cards.
        assert!(app.placements.iter().any(|p| p.name == "icon:omp"));
    }

    #[test]
    fn agent_avatars_sit_on_their_cards() {
        let mut app = board_app();
        let lines = render(&mut app, 200, 40);
        for (dir, name) in [
            ("mveek", "Review mveek"),
            ("jon", "Review jon"),
            ("lili", "Review lili"),
        ] {
            let Some(row) = card_line_of(&lines, name) else {
                panic!("{dir}: card line {name:?} not drawn");
            };
            // Grouped cards are indented by 4 past the pane's 3-column inset,
            // plus the 2-column state icon at the card's left edge, so the
            // picture sits at col 9.
            assert!(
                has_avatar(
                    app.placements(),
                    dir,
                    9,
                    row as u16,
                    avatar::AVATAR_COLS as u16,
                    avatar::AVATAR_ROWS as u16
                ),
                "{dir}: no {}x{} picture at row {row}",
                avatar::AVATAR_COLS,
                avatar::AVATAR_ROWS
            );
        }
    }

    #[test]
    fn master_is_root_of_its_worktrees() {
        use crate::checkout::Checkout;
        let in_checkout = |mut ag: Agent, top: &str| {
            ag.checkout = Some(Checkout {
                top: top.into(),
                main: "/app/w/main".into(),
            });
            ag
        };
        let mut app = App::new(test_feed(), false);
        app.agents = vec![
            in_checkout(
                agent("Review jon", "s1", 1, "/app/w/ai/jon", State::Waiting),
                "/app/w/ai/jon",
            ),
            in_checkout(
                agent("Review lili", "s2", 2, "/app/w/ai/lili", State::Idle),
                "/app/w/ai/lili",
            ),
            in_checkout(
                agent("Review main", "s3", 3, "/app/w/main", State::Working),
                "/app/w/main",
            ),
        ];
        app.styles = Styles::new(true);
        app.kitty = false;
        let lines = render(&mut app, 200, 40);
        assert!(
            !lines.iter().any(|l| l.contains("/app/w/ai (")),
            "worktrees under a running master keep a parent header"
        );
        let root = card_line_of(&lines, "Review main").expect("master card not drawn");
        let jon = card_line_of(&lines, "Review jon").expect("jon card not drawn");
        let lili = card_line_of(&lines, "Review lili").expect("lili card not drawn");
        assert!(
            root < jon && jon < lili,
            "master must head its tree: {root} {jon} {lili}"
        );
        // The tree rule sits after the three inset columns.
        let rule = |row: usize| lines[row].chars().nth(5);
        // The root's two rows are its avatar; the first child's elbow follows
        // directly beneath it.
        assert_eq!(rule(jon), Some('┣'));
        assert_eq!(rule(lili), Some('┗'));
        assert_eq!(
            rule(lili + 1),
            Some(' '),
            "rule runs past the last child's elbow"
        );
    }

    #[test]
    fn agents_group_under_their_worktree_parent() {
        let mut app = board_app();
        // A fourth agent in a shallow parent stays ungrouped.
        app.agents
            .push(agent("Solo", "solo1", 99, "/app/go-teams", State::Idle));
        let lines = render(&mut app, 200, 40);
        // Header for the shared /app/x parent (3 members).
        assert!(
            lines
                .iter()
                .any(|l| l.contains('x') && l.contains("/app/x") && l.contains("(3)")),
            "no group header: {:?}",
            lines
                .iter()
                .filter(|l| l.contains("/app/x ("))
                .collect::<Vec<_>>()
        );
        // Branch connectors on the grouped cards (┣ non-last, ┗ last).
        assert!(lines.iter().any(|l| l.contains('┣')), "no ┣ branch");
        assert!(lines.iter().any(|l| l.contains('┗')), "no ┗ branch");
        // The ungrouped agent's card has no tree rule before its name.
        let solo_row = card_line_of(&lines, "Solo").unwrap();
        assert!(
            !lines[solo_row]
                .chars()
                .take(8)
                .any(|c| matches!(c, '┃' | '┣' | '┗')),
            "solo card has a tree rule: {:?}",
            lines[solo_row]
        );
    }

    #[test]
    fn agent_cards_show_dir_under_the_name() {
        let mut app = board_app();
        let lines = render(&mut app, 200, 40);
        // Titled session: the full cwd sits on the line under the title,
        // and the state icon rides at the left of the title line itself.
        let row = card_line_of(&lines, "Review jon").unwrap();
        assert!(
            lines[row + 1].contains("/app/x/jon"),
            "no cwd under title: {:?}",
            lines[row + 1]
        );
        assert!(
            lines[row].contains('●') && !lines[row].contains("WAITING"),
            "state icon not at left of name line: {:?}",
            lines[row]
        );
        assert!(
            lines[row].find('●') < lines[row].find("Review jon"),
            "state icon not left of the name: {:?}",
            lines[row]
        );
        // Untitled session (name == dir): same full cwd under the dir name.
        app.agents[0].name = "mveek".into();
        let lines = render(&mut app, 200, 40);
        let row = card_line_of(&lines, "mveek").unwrap();
        assert!(
            lines[row + 1].contains("/app/x/mveek"),
            "no cwd under untitled name: {:?}",
            lines[row + 1]
        );
    }

    #[test]
    fn chat_avatar_sits_on_agent_bubble() {
        let mut app = board_app();
        app.tab = SessionTab::Conversation;
        app.agents[0].session.records = std::rc::Rc::new(vec![Record {
            time: Some(
                Utc.with_ymd_and_hms(2026, 12, 23, 2, 0, 0)
                    .unwrap()
                    .fixed_offset(),
            ),
            role: "assistant".into(),
            text: "hello".into(),
        }]);
        let lines = render(&mut app, 150, 40);
        let row = line_of(&lines, "02:00:00").expect("bubble head not drawn");
        assert!(lines[row].contains("mveek"));
        assert!(
            has_avatar(
                app.placements(),
                "mveek",
                145,
                row as u16,
                avatar::MINI_AVATAR_COLS as u16,
                avatar::MINI_AVATAR_ROWS as u16
            ),
            "no chat picture at row {row}: {:?}",
            app.placements()
        );
    }

    #[test]
    fn board_fits_width_and_draws_its_panes() {
        // At 120 columns the agents pane takes half the width and leaves the
        // chat too narrow for its header and placeholder, so the chat checks
        // run at 150.
        for w in [150u16, 90u16] {
            let mut app = board_app();
            app.tab = SessionTab::Conversation;
            let lines = render(&mut app, w, 40);
            for (i, l) in lines.iter().enumerate() {
                assert!(
                    text::display_width(l) <= w as usize,
                    "width {w}: line {i} is {} cells wide",
                    text::display_width(l)
                );
            }
            assert!(
                lines.iter().any(|l| l.contains("AGENTS [3]")),
                "width {w}: no top bar"
            );
            assert!(
                lines
                    .iter()
                    .any(|l| l.contains("CONVERSATION: Review mveek")),
                "width {w}: no chat header"
            );
            assert!(
                lines
                    .iter()
                    .any(|l| l.contains("Send message to active group...")),
                "width {w}: no input line"
            );
            assert!(
                lines.iter().any(|l| l.contains("SESSION Review mveek")),
                "width {w}: no session pane"
            );
            assert!(
                lines.iter().any(|l| l.contains("Switch Section")),
                "width {w}: no hints"
            );
            // The top bar is followed directly by the agents pane: no kanban lanes.
            for l in &lines {
                assert!(
                    !l.contains("Working (1)"),
                    "width {w}: kanban lane still drawn: {l:?}"
                );
                assert!(
                    !l.contains("Waiting (1)"),
                    "width {w}: kanban lane still drawn: {l:?}"
                );
                assert!(
                    !l.contains("Idle (1)"),
                    "width {w}: kanban lane still drawn: {l:?}"
                );
            }
            // The agents pane has no border: its title row starts blank.
            assert!(
                lines[0].starts_with(' '),
                "width {w}: agents pane has a border: {:?}",
                lines[0]
            );
        }
    }

    #[test]
    fn agents_pane_sizes_to_content() {
        // Sized to the longest name-plus-model row (min AGENTS_MIN_W),
        // capped at 40% of the width and AGENTS_W (96): the session pane
        // gets whatever the agents pane does not need.
        let pane_w = |app: &mut App, w: u16| {
            let lines = render(app, w, 40);
            lines[0].chars().position(|c| c == '╭').unwrap()
        };
        // Short names, no models: the minimum wins at every width.
        for w in [100u16, 120, 240] {
            let mut app = board_app();
            assert_eq!(pane_w(&mut app, w), 40, "width {w}: agents pane width");
        }
        // Long name + model: insets 6 + indent 4 + icon/avatar/vendor 10
        // + name 22 + model reserve 8 (2 + `ME-1.1`) = 50, until the
        // 40% cap bites.
        let mut app = board_app();
        app.agents[0].name = "a-very-long-agent-name".into();
        app.agents[0].model = "opencode-go/muse-ember-1.1".into();
        assert_eq!(pane_w(&mut app, 240), 50, "wide: agents pane width");
        assert_eq!(pane_w(&mut app, 120), 48, "120: agents pane width");
    }

    #[test]
    fn agents_pane_right_rule_shows_only_while_scrolling() {
        let mut app = board_app();
        let lines = render(&mut app, 120, 40);
        // The agents pane's rows run from row 2 down to the STATS pane's top
        // border, which sits under it at the same width.
        let pane_w = lines[0].chars().position(|c| c == '╭').unwrap();
        let rule_col = pane_w - 1;
        let stats = lines.iter().position(|l| l.contains("STATS")).unwrap();
        let rule_at =
            |lines: &[String]| (2..stats).any(|r| lines[r].chars().nth(rule_col) == Some('│'));
        assert!(!rule_at(&lines), "rule drawn although the cards fit");

        app.agents = (0..30)
            .map(|i| {
                agent(
                    &format!("A{i}"),
                    &format!("k{i}"),
                    i,
                    "/app/x/a",
                    State::Idle,
                )
            })
            .collect();
        let lines = render(&mut app, 120, 40);
        assert!(rule_at(&lines), "no rule while the cards scroll");
    }

    #[test]
    fn selected_agent_title_is_green_and_others_are_not() {
        let mut app = board_app();
        let buf = render_buffer(&mut app, 120, 40);
        let lines = render(&mut app, 120, 40);
        // Card 0 (`mveek`) is selected. Its title starts with `R` in the
        // agents pane (the first 60 columns).
        let title_fg = |name: &str| {
            let row = card_line_of(&lines, name).unwrap() as u16;
            let x = (0u16..60)
                .find(|&x| buf.cell((x, row)).unwrap().symbol() == "R")
                .unwrap();
            buf.cell((x, row)).unwrap().style().fg
        };
        assert_eq!(title_fg("Review mveek"), Some(Color::Green));
        assert_ne!(title_fg("Review jon"), Some(Color::Green));
        assert_ne!(title_fg("Review lili"), Some(Color::Green));
        // State icons are single glyphs at the cards' left edge; working
        // spins (frame 0 at rest, advancing with `spin`).
        let lines = render(&mut app, 120, 40);
        assert!(lines.iter().any(|l| l.contains('⣾')), "no working spinner");
        assert!(lines.iter().any(|l| l.contains('●')), "no waiting icon");
        assert!(lines.iter().any(|l| l.contains('○')), "no idle icon");
        app.spin = 3;
        let lines = render(&mut app, 120, 40);
        assert!(
            lines.iter().any(|l| l.contains('⢿')),
            "spinner did not advance"
        );
        assert!(
            !lines.iter().any(|l| l.contains('⣾')),
            "stale spinner frame drawn"
        );
        assert!(
            !lines
                .iter()
                .any(|l| l.contains("WORKING") || l.contains("WAITING") || l.contains("IDLE")),
            "state text still drawn"
        );
    }

    #[test]
    fn t_toggles_tool_results_in_chat() {
        let mut app = board_app();
        app.tab = SessionTab::Conversation;
        let fixed = chrono::FixedOffset::east_opt(0).unwrap();
        let rec = |role: &str, text: &str| Record {
            time: Some(Utc::now().with_timezone(&fixed)),
            role: role.into(),
            text: text.into(),
        };
        app.agents[0].session.records = std::rc::Rc::new(vec![
            rec("user", "ask"),
            rec("toolResult", "TOOLOUT"),
            rec("assistant", "done"),
        ]);
        let hidden = render(&mut app, 120, 40);
        assert!(
            !hidden.iter().any(|l| l.contains("TOOLOUT")),
            "tool result shown while hidden"
        );
        app.on_key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
        let shown = render(&mut app, 120, 40);
        assert!(
            shown.iter().any(|l| l.contains("TOOLOUT")),
            "tool result hidden after t"
        );
    }

    #[test]
    fn scroll_steps_past_hidden_tool_results() {
        let mut app = board_app();
        let fixed = chrono::FixedOffset::east_opt(0).unwrap();
        let rec = |role: &str| Record {
            time: Some(Utc::now().with_timezone(&fixed)),
            role: role.into(),
            text: "x".into(),
        };
        app.agents[0].session.records =
            std::rc::Rc::new(vec![rec("user"), rec("toolResult"), rec("assistant")]);
        app.tab = SessionTab::Conversation;
        app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
        // Up with tools hidden skips the tool result between the two messages.
        app.on_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE));
        assert_eq!(app.chat_back, 2, "up did not skip the hidden tool result");
        app.on_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE));
        assert_eq!(app.chat_back, 0, "down did not skip the hidden tool result");
    }

    #[test]
    fn timeline_pane_draws_axis_and_lanes() {
        use std::time::{Duration, SystemTime};
        let mut app = board_app();
        let now = SystemTime::now();
        let fixed = chrono::FixedOffset::east_opt(0).unwrap();
        let dt = |t: SystemTime| chrono::DateTime::<chrono::Utc>::from(t).with_timezone(&fixed);
        let rec = |secs_ago: u64, role: &str| Record {
            time: Some(dt(now - Duration::from_secs(secs_ago))),
            role: role.into(),
            text: "x".into(),
        };
        app.agents[0].session.started = Some(dt(now - Duration::from_secs(600)));
        app.agents[0].session.modified = Some(now - Duration::from_secs(60));
        app.agents[0].session.records = std::rc::Rc::new(vec![
            rec(500, "user"),
            rec(300, "assistant"),
            rec(120, "toolResult"),
        ]);
        app.agents[0].model = "claude-haiku-5-5".into();
        // Give jon a short mid-axis card so gridlines show in his idle track.
        app.agents[1].session.started = Some(dt(now - Duration::from_secs(500)));
        app.agents[1].session.modified = Some(now - Duration::from_secs(400));
        app.agents[1].session.records = std::rc::Rc::new(vec![rec(450, "user")]);
        // Focus the timeline so it is not dimmed to 25% by the unfocused
        // section post-pass.
        app.focus = Focus::Timeline;
        let lines = render(&mut app, 120, 40);
        assert!(
            lines.iter().any(|l| l.contains("TIMELINE")),
            "no timeline title"
        );
        assert!(lines.iter().any(|l| l.contains('┬')), "no axis ticks");
        // Lanes are rounded cards: corners, gridlines, and the model, the
        // newest record and the legend inside/next to the card.
        assert!(
            lines.iter().any(|l| l.contains('◖') && l.contains('◗')),
            "no pill caps"
        );
        assert!(lines.iter().any(|l| l.contains('┆')), "no gridlines");
        assert!(
            lines.iter().any(|l| l.contains("claude-haiku-5-5")),
            "no model in card"
        );
        assert!(lines.iter().any(|l| l.contains("mveek")), "no mveek lane");
        assert!(lines.iter().any(|l| l.contains("jon")), "no jon lane");
        assert!(
            lines.iter().any(|l| l.contains("active share")),
            "no legend"
        );
        // Pills are solid-filled in the agent's colour — but only up to
        // the last activity: nothing filled after the right cap.
        let buf = render_buffer(&mut app, 120, 40);
        let fill_c = view::sender_colour("mveek");
        assert!(
            (0..40u16).any(|y| (0..120u16)
                .any(|x| buf.cell((x, y)).map(|c| c.style().bg)
                    == Some(Some(Color::Indexed(fill_c))))),
            "no filled card cells"
        );
        let lane_row = lines
            .iter()
            .position(|l| l.contains("mveek") && l.contains('◖'))
            .unwrap() as u16;
        // The timeline sits right of the STATS pane, inside its
        // 4-column padding: derive the pane width from the pill's start
        // column (padding 4 + gutter 14 to its left), so the plot width
        // tracks whatever width the agents pane sized the stats pane to.
        let pill_x = lines[lane_row as usize]
            .chars()
            .position(|c| c == '◖')
            .unwrap() as u16;
        let stats_w = pill_x - 4 - 14;
        let plot_w = 120 - stats_w as i32 - 8 - 14;
        let xb = view::tl_pos(
            now - Duration::from_secs(60),
            now - Duration::from_secs(600),
            now,
            plot_w,
        );
        let cap_x = pill_x + xb as u16;
        assert_eq!(buf.cell((cap_x, lane_row)).unwrap().symbol(), "◗");
        assert!(
            (cap_x + 1..119u16).all(
                |x| buf.cell((x, lane_row)).unwrap().style().bg != Some(Color::Indexed(fill_c))
            ),
            "fill colour leaks past the pill end"
        );
        assert!(
            buf.cell((119, lane_row)).unwrap().style().bg != Some(Color::Indexed(fill_c)),
            "fill colour at the pane's right edge"
        );
        // Position mapping clamps and hits the ends.
        let (t0, t1) = (now - Duration::from_secs(600), now);
        assert_eq!(view::tl_pos(t0, t0, t1, 101), 0);
        assert_eq!(view::tl_pos(t1, t0, t1, 101), 100);
        assert_eq!(view::tl_pos(t0 - Duration::from_secs(60), t0, t1, 101), 0);
        assert_eq!(view::tl_pos(t1 + Duration::from_secs(60), t0, t1, 101), 100);
    }

    #[test]
    fn scrollbars_show_only_when_content_overflows() {
        fn thumb_on(buf: &ratatui::buffer::Buffer, x: u16, y0: u16, y1: u16) -> bool {
            (y0..=y1).any(|y| buf.cell((x, y)).map(|c| c.symbol()) == Some("█"))
        }
        // Nothing overflows with three quiet agents at 120x40: no thumbs on
        // the agents pane's right border or the timeline's (col 119). The
        // agents pane is sized to its content, so its border is wherever
        // the session pane's corner landed.
        let mut app = board_app();
        let pane_col = render(&mut app, 120, 40)[0]
            .chars()
            .position(|c| c == '╭')
            .unwrap() as u16;
        let buf = render_buffer(&mut app, 120, 40);
        assert!(
            !thumb_on(&buf, pane_col - 1, 1, 38),
            "agents thumb without overflow"
        );
        assert!(
            !thumb_on(&buf, 119, 28, 38),
            "timeline thumb without overflow"
        );

        // Fifteen agents overflow the agents pane (visible cards < 15) and
        // the timeline (8 lanes shown at this height).
        for i in 0..12 {
            let mut ag = agent(
                &format!("Extra {i}"),
                &format!("sx{i}"),
                10 + i,
                &format!("/app/x/extra{i}"),
                State::Idle,
            );
            ag.session.records = std::rc::Rc::new(vec![Record {
                time: None,
                role: "user".into(),
                text: "x".into(),
            }]);
            app.agents.push(ag);
        }
        let buf = render_buffer(&mut app, 120, 40);
        assert!(
            thumb_on(&buf, pane_col - 1, 1, 30),
            "no agents thumb on overflow"
        );
        assert!(thumb_on(&buf, 119, 15, 30), "no timeline thumb on overflow");

        // A long conversation overflows the chat pane (right border col 119).
        let mut app = board_app();
        app.tab = SessionTab::Conversation;
        app.agents[0].session.records = std::rc::Rc::new(
            (0..30)
                .map(|i| Record {
                    time: None,
                    role: if i % 2 == 0 { "user" } else { "assistant" }.into(),
                    text: format!("message {i}"),
                })
                .collect(),
        );
        let buf = render_buffer(&mut app, 120, 40);
        assert!(thumb_on(&buf, 119, 1, 30), "no chat thumb on overflow");

        // The session details overflow their band (right border col 119).
        let mut app = board_app();
        app.tab = SessionTab::Conversation;
        app.sess_back = 2;
        let buf = render_buffer(&mut app, 120, 40);
        assert!(thumb_on(&buf, 119, 1, 8), "no session thumb on overflow");
    }

    #[test]
    fn stats_pane_shows_model_usage_shares() {
        let mut app = board_app();
        // A long agent name widens the agents pane (and the stats pane
        // under it) enough for initials + full model name to fit.
        app.agents[0].name = "Review mveek a-very-long-agent-name".into();
        app.agents[0]
            .session
            .model_tokens
            .insert("claude-haiku-5-5".into(), 300);
        app.agents[0].session.records = std::rc::Rc::new(vec![Record {
            time: Some(Utc::now().with_timezone(&chrono::FixedOffset::east_opt(0).unwrap())),
            role: "user".into(),
            text: "x".into(),
        }]);
        app.agents[1]
            .session
            .model_tokens
            .insert("qwen3.7-plus".into(), 100);
        app.agents[2]
            .session
            .model_tokens
            .insert("claude-haiku-5-5".into(), 0);
        let lines = render(&mut app, 120, 40);
        assert!(lines.iter().any(|l| l.contains("STATS")), "no stats title");
        assert!(
            lines.iter().any(|l| l.contains("total 400 tokens")),
            "no total row"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains("CH-5.5 claude-haiku-5-5") && l.contains("75%")),
            "no 75% claude row with initials"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains("QP-3.7 qwen3.7-plus") && l.contains("25%")),
            "no 25% qwen row with initials"
        );
        // The timeline next to it is borderless: its lane row does not start
        // with a border glyph at the stats pane's right edge.
        let buf = render_buffer(&mut app, 120, 40);
        let lane_row = lines
            .iter()
            .position(|l| l.contains("mveek") && l.contains('◖'))
            .unwrap() as u16;
        let stats_line = lines.iter().find(|l| l.contains("STATS")).unwrap();
        let stats_w = stats_line.chars().position(|c| c == '╮').unwrap() as u16 + 1;
        assert_ne!(buf.cell((stats_w, lane_row)).unwrap().symbol(), "│");
    }

    #[test]
    fn tab_cycles_pane_focus_and_keys_act_on_it() {
        let mut app = board_app();
        let press =
            |app: &mut App, code: KeyCode| app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
        assert_eq!(app.focus, Focus::Agents);
        // Tab cycles the four sections: Agents -> Conversation -> Stats ->
        // Timeline -> Agents. No inner stops in Conversation.
        for want in [
            Focus::Conversation,
            Focus::Stats,
            Focus::Timeline,
            Focus::Agents,
        ] {
            assert!(!press(&mut app, KeyCode::Tab));
            assert_eq!(app.focus, want);
        }
        // Shift+Tab (BackTab) walks the same cycle in reverse.
        for want in [
            Focus::Timeline,
            Focus::Stats,
            Focus::Conversation,
            Focus::Agents,
        ] {
            assert!(!app.on_key(KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT)));
            assert_eq!(app.focus, want);
        }
        // c jumps to Conversation and back to Agents; esc returns to Agents.
        assert!(!press(&mut app, KeyCode::Char('c')));
        assert_eq!(app.focus, Focus::Conversation);
        assert!(!press(&mut app, KeyCode::Char('c')));
        assert_eq!(app.focus, Focus::Agents);
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.focus, Focus::Conversation);
        assert!(!press(&mut app, KeyCode::Esc));
        assert_eq!(app.focus, Focus::Agents);
        // Down moves the selection with Agents focused…
        assert!(!press(&mut app, KeyCode::Down));
        assert_eq!(app.sel, 1);
        // …and with Stats focused (lane navigation shares the selection)…
        press(&mut app, KeyCode::Tab);
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.focus, Focus::Stats);
        assert!(!press(&mut app, KeyCode::Down));
        assert_eq!(app.sel, 2);
        // …while Conversation focused scrolls the chat (sel unchanged).
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Char('c'));
        assert_eq!(app.focus, Focus::Conversation);
        assert!(!press(&mut app, KeyCode::Down));
        assert_eq!(app.sel, 2);
        // …and q and ctrl+c quit.
        assert!(press(&mut app, KeyCode::Char('q')));
        assert!(app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)));
    }

    #[test]
    fn models_follow_names_on_the_card_line() {
        let mut app = board_app();
        app.agents[0].model = "opencode-go/muse-ember-1.1".into();
        app.agents[1].model = "claude-haiku-5-5".into();
        let lines = render(&mut app, 200, 40);
        // Each model sits two spaces after its agent's name on the same
        // line (no fixed column, no gap between name and model).
        for (name, model) in [("Review mveek", "ME-1.1"), ("Review jon", "CH-5.5")] {
            let line = lines
                .iter()
                .find(|l| l.contains(name))
                .unwrap_or_else(|| panic!("{name} card missing"));
            let at = |s: &str| line.find(s).map(|b| line[..b].chars().count());
            let (n, m) = (at(name).unwrap(), at(model).expect("model missing"));
            assert_eq!(
                m - n,
                name.chars().count() + 2,
                "{model} not right after {name}: {line:?}"
            );
        }
        assert!(lines.iter().any(|l| l.contains('⣾')));
        assert!(lines.iter().any(|l| l.contains('●')));
    }

    #[test]
    fn model_legend_lists_initials_and_full_names() {
        let mut app = board_app();
        app.agents[0].model = "opencode-go/muse-ember-1.1".into();
        app.agents[1].model = "claude-haiku-5-5".into();
        // A repeat of the first model (provider-prefixed differently)
        // must not add a second entry.
        app.agents[2].model = "muse-ember-1.1".into();
        let lines = render(&mut app, 200, 40);
        for entry in ["ME-1.1 = muse-ember-1.1", "CH-5.5 = claude-haiku-5-5"] {
            assert!(
                lines.iter().any(|l| l.contains(entry)),
                "no model legend entry {entry:?}"
            );
        }
        let dupes: usize = lines.iter().map(|l| l.matches("ME-1.1 = ").count()).sum();
        assert_eq!(dupes, 1, "duplicate model legend entry");
        // The borderless legend sits at the very bottom right: model
        // entries on top, a divider row, then the states at the bottom.
        let row_of = |needle: &str| {
            lines
                .iter()
                .position(|l| l.contains(needle))
                .unwrap_or_else(|| panic!("{needle} row missing"))
        };
        assert!(
            row_of("ME-1.1 = ") < row_of("✓ done"),
            "model legend not above the state legend"
        );
        assert_eq!(
            row_of("⣾ working"),
            row_of("CH-5.5 = ") + 2,
            "no single divider row between models and states"
        );
        // Right-aligned: both model lines end in the same column.
        let end_col = |needle: &str| {
            let line = &lines[row_of(needle)];
            let b = line.find(needle).unwrap() + needle.len();
            line[..b].chars().count()
        };
        assert_eq!(
            end_col("ME-1.1 = muse-ember-1.1"),
            end_col("CH-5.5 = claude-haiku-5-5"),
            "model legend lines not right-aligned"
        );
        // Right-aligned: after the widest model line only the pane's
        // right padding (3 columns) separates it from the session border.
        let ch_line = &lines[row_of("CH-5.5 = ")];
        let ch_end =
            ch_line.find("CH-5.5 = claude-haiku-5-5").unwrap() + "CH-5.5 = claude-haiku-5-5".len();
        let after = &ch_line[ch_end..];
        let gap = after
            .find('│')
            .unwrap_or_else(|| panic!("session border after legend missing: {ch_line:?}"));
        assert_eq!(
            after[..gap].chars().count(),
            3,
            "model legend not right-aligned in the agents pane: {ch_line:?}"
        );
    }

    #[test]
    fn status_icons_share_one_column_and_legend_sits_bottom_right() {
        use crate::model::Sub;
        let mut app = board_app();
        app.agents[0].subs = vec![Sub {
            name: "HelperSub".into(),
            state: State::Working,
            model: String::new(),
            subs: Vec::new(),
            session: Session::default(),
        }];
        let lines = render(&mut app, 200, 40);
        // Every status glyph (cards and the sub row) sits in the same
        // column: the pane's left content column.
        let col_of = |name: &str, glyph: char| {
            let line = lines
                .iter()
                .find(|l| l.contains(name))
                .unwrap_or_else(|| panic!("{name} row missing"));
            line.chars()
                .position(|c| c == glyph)
                .unwrap_or_else(|| panic!("{glyph} on {name} row: {line:?}"))
        };
        let cols = [
            col_of("Review mveek", '⣾'),
            col_of("Review jon", '●'),
            col_of("Review lili", '○'),
            col_of("HelperSub", '⣾'),
        ];
        assert!(
            cols.windows(2).all(|w| w[0] == w[1]),
            "status icons not in one column: {cols:?}"
        );
        // The borderless legend sits at the very bottom right of the
        // agents pane: a vertical entry per state on consecutive rows,
        // text right-aligned, the last state on the pane's last row.
        let entries = ["⣾ working", "● waiting", "○ idle", "✓ done"];
        let rows: Vec<usize> = entries
            .iter()
            .map(|e| {
                lines
                    .iter()
                    .position(|l| l.contains(e))
                    .unwrap_or_else(|| panic!("legend entry {e} missing"))
            })
            .collect();
        assert!(
            rows.windows(2).all(|w| w[1] == w[0] + 1),
            "state legend not vertical on consecutive rows: {rows:?}"
        );
        // Right-aligned: every entry ends in the same column.
        let end_cols: Vec<usize> = entries
            .iter()
            .zip(&rows)
            .map(|(e, r)| {
                let line = &lines[*r];
                let b = line.find(e).unwrap() + e.len();
                line[..b].chars().count()
            })
            .collect();
        assert!(
            end_cols.windows(2).all(|w| w[0] == w[1]),
            "legend entries not right-aligned: {end_cols:?}"
        );
        // Right-aligned at the very bottom: after the widest state line
        // ("⣾ working") only the pane's right padding (3 columns)
        // separates it from the session border, and "done" sits on the
        // pane's last body row (the hints line is below it).
        let working_line = &lines[rows[0]];
        let work_end = working_line.find("working").unwrap() + "working".len();
        let after = &working_line[work_end..];
        let gap = after
            .find('│')
            .unwrap_or_else(|| panic!("session border after legend missing: {working_line:?}"));
        assert_eq!(
            after[..gap].chars().count(),
            3,
            "state legend not right-aligned in the agents pane: {working_line:?}"
        );
        // "Done" is one row above the agents pane's last row — just
        // above the conversation pane's lower border beside it (the
        // STATS pane below starts two rows on).
        let stats_row = lines
            .iter()
            .position(|l| l.contains("STATS"))
            .expect("stats pane missing");
        assert_eq!(
            rows[3],
            stats_row - 2,
            "state legend bottom not just above the conversation pane's lower border"
        );
        assert!(
            rows[3] < lines.len() - 1 && !lines.last().unwrap().contains("waiting"),
            "legend still on the hints line"
        );
    }

    #[test]
    fn unfocused_sections_dim_to_quarter_brightness() {
        use ratatui::style::Color::*;
        use std::time::{Duration, SystemTime};
        let mut app = board_app();
        let now = SystemTime::now();
        let fixed = chrono::FixedOffset::east_opt(0).unwrap();
        let dt = |t: SystemTime| chrono::DateTime::<chrono::Utc>::from(t).with_timezone(&fixed);
        app.agents[0].session.started = Some(dt(now - Duration::from_secs(600)));
        app.agents[0].session.modified = Some(now - Duration::from_secs(60));
        app.agents[0].session.records = std::rc::Rc::new(vec![Record {
            time: Some(dt(now - Duration::from_secs(120))),
            role: "user".into(),
            text: "x".into(),
        }]);
        // Agents focused (default): the conversation section's selected
        // title keeps its colour, the agents' title does too; check the
        // stats/timeline dim instead via a focused cell colour: the
        // timeline lane fill (indexed sender colour) must darken while
        // Agents is focused and stay put when Timeline is focused.
        // Dimmed: the fill is the sender colour scaled to 25% in RGB, hue
        // preserved (red channel still dominant for an orange sender).
        let want = crate::tui::view::sender_colour("mveek");
        let is_dimmed_fill = |app: &mut App| -> bool {
            use ratatui::style::Modifier;
            let buf = render_buffer(app, 120, 40);
            // mveek model: indexed hues are kept, the cell gains DIM.
            // Dimmed = a timeline fill cell carries DIM; undimmed = a fill
            // cell of the sender colour without DIM.
            let dimmed = (0..40u16)
                .flat_map(|y| (0..120u16).map(move |x| (x, y)))
                .any(|(x, y)| {
                    buf.cell((x, y)).is_some_and(|c| {
                        c.modifier.contains(Modifier::DIM)
                            && matches!(c.style().bg, Some(Indexed(i)) if i == want)
                    })
                });
            dimmed
        };
        assert!(
            is_dimmed_fill(&mut app),
            "timeline fill not dimmed (hue lost?) while Agents focused"
        );
        app.focus = Focus::Timeline;
        assert!(
            !is_dimmed_fill(&mut app),
            "timeline fill dimmed while Timeline focused"
        );
    }

    #[test]
    fn down_enters_sub_rows_and_shows_their_chat() {
        use crate::model::Sub;
        use std::rc::Rc;
        let rec = |text: &str| Record {
            time: None,
            role: "assistant".into(),
            text: text.into(),
        };
        let mut app = board_app();
        let mut sub = Sub {
            name: "Helper".into(),
            state: State::Working,
            model: "muse-ember-1.1".into(),
            subs: Vec::new(),
            session: Session::default(),
        };
        sub.session.path = "/t/Helper.jsonl".into();
        sub.session.records = Rc::new(vec![rec("sub says hi")]);
        app.agents[0].subs = vec![sub];
        // Down from the first card selects its subagent; chat follows.
        app.move_sel(0, 1);
        assert_eq!(app.sel, 0);
        assert_eq!(app.sub_sel.as_deref(), Some("/t/Helper.jsonl"));
        assert_eq!(app.conversation().records[0].text, "sub says hi");
        // Down again moves to the next agent's card.
        app.move_sel(0, 1);
        assert_eq!(app.sel, 1);
        assert!(app.sub_sel.is_none());
        // Up returns to the subagent row.
        app.move_sel(0, -1);
        assert_eq!(app.sel, 0);
        assert_eq!(app.sub_sel.as_deref(), Some("/t/Helper.jsonl"));
        // Up again returns to the parent card.
        app.move_sel(0, -1);
        assert!(app.sub_sel.is_none());
        // The sub row renders with its model and name.
        app.move_sel(0, 1);
        let lines = render(&mut app, 200, 40);
        assert!(
            card_line_of(&lines, "Helper").is_some(),
            "sub row not drawn: {:?}",
            lines.iter().take(12).collect::<Vec<_>>()
        );
        assert!(
            card_line_of(&lines, "ME-1.1").is_some(),
            "sub model initials not drawn on its row"
        );
    }

    #[test]
    fn a_toggles_inactive_subagents() {
        use crate::model::Sub;
        let mut app = board_app();
        let sub = |name: &str, state: State| Sub {
            name: name.into(),
            state,
            model: String::new(),
            subs: Vec::new(),
            session: Session::default(),
        };
        app.agents[0].subs = vec![
            sub("LiveSub", State::Working),
            sub("DoneSub", State::Done),
            sub("IdleSub", State::Idle),
        ];
        // Off by default: only the working subagent shows.
        let lines = render(&mut app, 120, 40);
        assert!(card_line_of(&lines, "LiveSub").is_some());
        assert!(card_line_of(&lines, "DoneSub").is_none());
        assert!(card_line_of(&lines, "IdleSub").is_none());
        // `a` shows the inactive ones, pressing again hides them.
        assert!(!app.on_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE)));
        let lines = render(&mut app, 120, 40);
        assert!(card_line_of(&lines, "DoneSub").is_some());
        assert!(card_line_of(&lines, "IdleSub").is_some());
        assert!(!app.on_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE)));
        let lines = render(&mut app, 120, 40);
        assert!(card_line_of(&lines, "DoneSub").is_none());
    }

    #[test]
    fn history_scroll_shows_five_and_clamps_to_the_list() {
        let mut app = board_app();
        let row = |i: usize| Earlier {
            path: format!("/t/{i}.jsonl"),
            started: None,
            id: format!("id{i}"),
        };
        app.earlier = (0..7).map(row).collect();
        // History scrolling is now direct (no focus stop).
        app.scroll_history(1);
        assert_eq!(app.hist_back, 1);
        for _ in 0..10 {
            app.scroll_history(1);
        }
        // Seven sessions with five visible: the window starts at most at 2.
        assert_eq!(app.hist_back, 2);
        assert_eq!(app.chat_back, 0);
        app.move_sel(0, 1);
        assert_eq!(app.hist_back, 0);
    }

    #[test]
    fn brackets_show_earlier_transcripts_and_return_to_live() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("e.jsonl");
        std::fs::write(
            &path,
            concat!(
                r#"{"type":"session","id":"e1","cwd":"/app/x","timestamp":"2026-12-24T00:00:00Z"}"#,
                "\n",
                r#"{"type":"message","message":{"role":"user","content":"earlier prompt","timestamp":"2026-12-24T00:01:00Z"}}"#,
                "\n",
            ),
        )
        .unwrap();
        let mut app = board_app();
        app.earlier = vec![Earlier {
            path: path.to_string_lossy().into_owned(),
            started: None,
            id: "e1".into(),
        }];
        let live = app.agents[app.sel].session.path.clone();
        assert!(!app.on_key(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::SHIFT)));
        assert_eq!(app.conversation().records[0].text, "earlier prompt");
        assert_eq!(app.labels[&app.earlier[0].path], "earlier prompt");
        app.on_key(KeyEvent::new(KeyCode::Char('['), KeyModifiers::SHIFT));
        assert_eq!(app.hist_sel, None);
        assert_eq!(app.conversation().path, live);
    }

    #[test]
    fn braces_switch_session_tabs() {
        let mut app = board_app();
        assert_eq!(app.tab, SessionTab::Kanban);
        app.on_key(KeyEvent::new(KeyCode::Char('}'), KeyModifiers::SHIFT));
        assert_eq!(app.tab, SessionTab::Conversation);
        app.on_key(KeyEvent::new(KeyCode::Char('{'), KeyModifiers::SHIFT));
        assert_eq!(app.tab, SessionTab::Kanban);
    }

    #[test]
    fn kanban_board_mirrors_all_agents_across_projects() {
        // Regression: the board used to scope to the selected agent's
        // project, so a working agent elsewhere (psmem) never appeared.
        let mut app = board_app();
        app.agents.push(agent(
            "psmem",
            "s4",
            4,
            "/app/contrib/psmem",
            State::Working,
        ));
        app.rebuild_tickets();
        let by_status = |s: kanban::Status| app.tickets.iter().filter(|t| t.status == s).count();
        assert_eq!(app.tickets.len(), 3);
        assert_eq!(by_status(kanban::Status::Open), 1);
        assert_eq!(by_status(kanban::Status::Pending), 2);
        assert!(app.tickets.iter().any(|t| t.key == "s4"));
        // s3 is idle: no active task, no ticket.
        assert!(app.tickets.iter().all(|t| t.key != "s3"));
    }

    #[test]
    fn kanban_tab_is_the_default_and_draws_its_columns() {
        let mut app = board_app();
        app.tickets = app.agents.iter().map(kanban::Ticket::from_agent).collect();
        app.kanban_sel = Some(app.tickets[0].id.clone());
        let lines = render(&mut app, 150, 40);
        let text = lines.join("\n");
        assert!(text.contains("Kanban"), "no Kanban tab pill:\n{text}");
        assert!(
            text.contains("Conversation"),
            "no Conversation tab pill:\n{text}"
        );
        assert!(text.contains("OPEN [1]"), "no OPEN column:\n{text}");
        assert!(text.contains("PENDING [2]"), "no PENDING column:\n{text}");
        assert!(text.contains("CLOSED [0]"), "no CLOSED column:\n{text}");
    }

    #[test]
    fn kanban_cards_are_bordered_with_model_and_icon() {
        let mut app = board_app();
        app.tickets = app.agents.iter().map(kanban::Ticket::from_agent).collect();
        app.tickets[0].model = "muse-ember".into();
        app.kanban_sel = Some(app.tickets[0].id.clone());
        let buf = render_buffer(&mut app, 200, 40);
        let fg = |x: u16, y: u16| buf.cell((x, y)).map(|c| (c.symbol().to_string(), c.bg));
        let lines: Vec<String> = (0..buf.area.height)
            .map(|y| {
                (0..buf.area.width)
                    .map(|x| buf.cell((x, y)).map(|c| c.symbol()).unwrap_or(" "))
                    .collect::<String>()
            })
            .collect();
        let text = lines.join("\n");
        // Rounded card border, project eyebrow, dim model name, vendor
        // icon at the right of its row — no kind text, no initials chip.
        assert!(text.contains('╭'), "no card border:\n{text}");
        assert!(
            text.contains("↑ mveek · Review mveek"),
            "no project·agent eyebrow:\n{text}"
        );
        assert!(
            !text.contains(" omp "),
            "kind shown as text, not icon:\n{text}"
        );
        assert!(text.contains("muse-ember"), "no model name:\n{text}");
        assert!(!text.contains(" RM "), "initials chip still drawn:\n{text}");
        let pill_row = line_of(&lines, "muse-ember").expect("pill row");
        let model_x = lines[pill_row][..lines[pill_row].find("muse-ember").unwrap()]
            .chars()
            .count() as u16;
        // The vendor icon is placed on the model row, right of the model
        // (the rightmost such placement: the Open card shares the row).
        let icon = app
            .placements()
            .iter()
            .filter(|p| p.name == "icon:omp" && p.row == pill_row as u16)
            .max_by_key(|p| p.col)
            .expect("no vendor icon on kanban model row");
        assert_eq!((icon.cols, icon.rows), (2, 1));
        assert!(
            icon.col > model_x + "muse-ember".len() as u16,
            "vendor icon not right of the model: col {} model_x {model_x}",
            icon.col
        );
        // The agent's mini avatar (2×1, as in conversation bubbles) sits
        // before the card title in the session pane; the agents pane
        // keeps its 4×2 placement for "mveek".
        let card_avatars: Vec<_> = app
            .placements()
            .iter()
            .filter(|p| p.name == "mveek" && p.cols == 2 && p.rows == 1 && p.col > 40)
            .collect();
        assert_eq!(card_avatars.len(), 1, "kanban mini avatar");
        assert_eq!(
            app.placements()
                .iter()
                .filter(|p| p.name == "mveek" && p.cols == 4 && p.rows == 2)
                .count(),
            1,
            "agents-pane avatar grew or moved"
        );
        // The model name itself is plain dim text, no fill.
        assert_eq!(
            fg(model_x, pill_row as u16).map(|(_, bg)| bg),
            Some(ratatui::style::Color::Reset),
            "model name still filled"
        );
        // One-line title: the card is five rows tall (borders, eyebrow,
        // title, model row) and the next card starts directly below it,
        // no blank row between tickets.
        assert!(
            lines[pill_row + 1].contains('╰'),
            "no card bottom border under the model row:\n{}",
            lines[pill_row + 1]
        );
        assert!(
            lines[pill_row + 2].contains('╭'),
            "next card not directly below:\n{}",
            lines[pill_row + 2]
        );
    }

    #[test]
    fn kanban_arrows_walk_columns_and_enter_opens_the_agent() {
        let mut app = board_app();
        app.tickets = app.agents.iter().map(kanban::Ticket::from_agent).collect();
        // s2 is Waiting: the only Open card. s1 Working: Pending.
        app.kanban_sel = Some(app.tickets[1].id.clone());
        app.focus = Focus::Conversation;
        app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE));
        // Open has one card: Down stays, Right crosses to Pending.
        assert_eq!(app.kanban_sel.as_deref(), Some(app.tickets[1].id.as_str()));
        app.on_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert_eq!(app.kanban_sel.as_deref(), Some(app.tickets[0].id.as_str()));
        app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(app.tab, SessionTab::Conversation);
        assert_eq!(app.agents[app.sel].key, "s1");
    }

    #[test]
    fn gone_agent_becomes_a_closed_tombstone_after_two_polls() {
        let mut app = board_app();
        let prev = app.agents.clone();
        let next = prev[1..].to_vec();
        let now = SystemTime::now();
        app.note_gone(&next, true, now);
        assert!(app.closed.is_empty());
        app.agents = next.clone();
        app.note_gone(&next, true, now);
        assert_eq!(app.closed.len(), 1);
        assert_eq!(app.closed[0].key, "s1");
        assert_eq!(app.closed[0].status, kanban::Status::Closed);
        // A failed poll never closes a card.
        let mut app = board_app();
        app.note_gone(&app.agents[1..].to_vec(), false, now);
        app.note_gone(&app.agents[1..].to_vec(), false, now);
        assert!(app.closed.is_empty());
        // An idle agent (s3) never held a ticket: exiting leaves none.
        let mut app = board_app();
        let without_idle: Vec<Agent> = app
            .agents
            .iter()
            .filter(|a| a.key != "s3")
            .cloned()
            .collect();
        app.note_gone(&without_idle, true, now);
        app.agents = without_idle.clone();
        app.note_gone(&without_idle, true, now);
        assert!(app.closed.is_empty());
    }

    #[test]
    fn closed_tombstones_survive_a_restart_via_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kanban-cache.json");
        let now = SystemTime::now();
        let mut app = board_app();
        app.cache_path = Some(path.clone());
        let next = app.agents[1..].to_vec();
        app.note_gone(&next, true, now);
        app.agents = next.clone();
        app.note_gone(&next, true, now);
        assert!(path.exists(), "cache file not written");
        let mut restarted = board_app();
        restarted.cache_path = Some(path);
        restarted.load_cache();
        assert_eq!(restarted.closed.len(), 1);
        assert_eq!(restarted.closed[0].key, "s1");
        assert_eq!(restarted.closed[0].status, kanban::Status::Closed);
        // With nothing live, the cached closures are the board.
        restarted.agents = Vec::new();
        restarted.rebuild_tickets();
        assert_eq!(restarted.tickets.len(), 1);
        assert_eq!(restarted.tickets[0].key, "s1");
    }

    #[test]
    fn startup_seeding_writes_the_cache_and_persists_earlier_closures() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("kanban-cache.json");
        let mut app = board_app();
        app.cache_path = Some(path.clone());
        // First board build writes the file even with nothing to seed.
        app.seed_cache();
        assert!(path.exists(), "cache file not written at startup");
        // An earlier-session closure on the board joins the persisted set.
        app.tickets = vec![kanban::Ticket::from_earlier(
            crate::source::Kind::Omp,
            "mveek",
            "/app/x/mveek",
            "/app/x/mveek",
            &Earlier {
                path: "/t/old.jsonl".into(),
                started: None,
                id: "old".into(),
            },
        )];
        app.seed_cache();
        assert_eq!(app.seeded.len(), 1);
        let mut restarted = board_app();
        restarted.cache_path = Some(path);
        restarted.load_cache();
        assert_eq!(restarted.seeded.len(), 1);
        assert_eq!(restarted.seeded[0].id, "omp:/t/old.jsonl");
        assert!(restarted.closed.is_empty());
    }

    #[test]
    fn closed_card_titles_fill_from_transcript_labels() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.jsonl");
        std::fs::write(
            &path,
            concat!(
                r#"{"type":"session","id":"e9","cwd":"/app/x","timestamp":"2026-12-24T00:00:00Z"}"#,
                "\n",
                r#"{"type":"message","message":{"role":"user","content":"fix the pager","timestamp":"2026-12-24T00:01:00Z"}}"#,
                "\n",
            ),
        )
        .unwrap();
        let mut app = board_app();
        app.tickets = vec![kanban::Ticket::from_earlier(
            crate::source::Kind::Omp,
            "mveek",
            "/app/x",
            "/app/x",
            &Earlier {
                path: path.to_string_lossy().into_owned(),
                started: None,
                id: "e9".into(),
            },
        )];
        assert_eq!(app.tickets[0].title, "e9");
        app.ensure_kanban_labels();
        assert_eq!(app.tickets[0].title, "fix the pager");
        assert_eq!(
            app.labels.get(path.to_str().unwrap()).map(String::as_str),
            Some("fix the pager")
        );
    }

    #[test]
    fn tombstone_title_loads_the_session_title_and_sticks_across_rebuilds() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gone.jsonl");
        std::fs::write(
            &path,
            concat!(
                r#"{"type":"title","title":"Real session title"}"#,
                "\n",
                r#"{"type":"session","id":"e9","cwd":"/app/x","timestamp":"2026-12-24T00:00:00Z"}"#,
                "\n",
                r#"{"type":"message","message":{"role":"user","content":"fix the pager","timestamp":"2026-12-24T00:01:00Z"}}"#,
                "\n",
            ),
        )
        .unwrap();
        let mut gone = agent("cwdname", "gonekey", 9, "/app/x", State::Working);
        gone.session.path = path.to_string_lossy().into_owned();
        let mut app = board_app();
        app.closed = vec![kanban::Ticket::tombstone(&gone, SystemTime::now())];
        app.tickets = app.closed.clone();
        assert_eq!(app.tickets[0].title, "cwdname");
        app.ensure_kanban_labels();
        assert_eq!(app.tickets[0].title, "Real session title");
        assert_eq!(app.closed[0].title, "Real session title");
        // The next rebuild re-clones tombstones; the loaded title stays.
        app.rebuild_tickets();
        let t = app
            .tickets
            .iter()
            .find(|t| t.id == app.closed[0].id)
            .expect("tombstone on the board");
        assert_eq!(t.title, "Real session title");
    }

    #[test]
    fn chat_scroll_clamps_and_resets_on_selection_change() {
        let mut app = board_app();
        app.agents[0].session.records = std::rc::Rc::new(vec![
            Record {
                time: None,
                role: "user".into(),
                text: "one".into(),
            },
            Record {
                time: None,
                role: "assistant".into(),
                text: "two".into(),
            },
        ]);
        app.focus = Focus::Conversation;
        app.scroll(5);
        assert_eq!(app.chat_back, 1);
        app.scroll(-5);
        assert_eq!(app.chat_back, 0);
        app.chat_back = 1;
        // Moving to the next agent resets the scroll position.
        app.move_sel(0, 1);
        assert_eq!(app.sel, 1);
        assert_eq!(app.chat_back, 0);
        // Selection is linear across agents, past state boundaries.
        app.move_sel(0, 1);
        assert_eq!(app.sel, 2);
        app.move_sel(0, -5);
        assert_eq!(app.sel, 0);
        app.move_sel(1, 0);
        assert_eq!(app.sel, 1);
    }

    #[test]
    fn bubble_emits_sender_colour_when_colour_is_on() {
        let app = board_app();
        let r = Record {
            time: Some(
                Utc.with_ymd_and_hms(2026, 12, 23, 2, 0, 0)
                    .unwrap()
                    .fixed_offset(),
            ),
            role: "assistant".into(),
            text: "hello".into(),
        };
        let lines = view::bubble_lines(&app, "jon", &r, 40, 20, false);
        assert!(
            lines
                .iter()
                .any(|l| l.spans.iter().any(|s| s.style.fg.is_some())),
            "bubble has no coloured span"
        );
    }

    #[test]
    fn colour_profile_handles_no_color_and_dumb() {
        let cases = [
            ("CI on terminal, truecolor", false, "xterm-256color", true),
            ("NO_COLOR keeps colours off", true, "xterm-256color", false),
            ("TERM=dumb keeps colours off", false, "dumb", false),
            ("normal terminal has colours", false, "xterm-256color", true),
        ];
        for (name, no_color, term, want) in cases {
            assert_eq!(colour_for(no_color, term), want, "{name}");
        }
    }

    #[test]
    fn generated_avatars_are_deterministic_with_rounded_corners() {
        for name in ["david", "go-teams", "jon", "lili", "mveek", "brand-new-dir"] {
            let a = avatar::generate(name, 1);
            let b = avatar::generate(name, 2);
            assert_eq!(a.name, name);
            assert_eq!((a.width, a.height), (128, 128), "{name}");
            assert_eq!(a.rgba, b.rgba, "{name}: same name, different picture");
            // Top-left pixel is outside the rounded corner, centre is opaque.
            assert_eq!(a.pixel(0, 0)[3], 0, "{name} corner not transparent");
            assert_eq!(a.pixel(64, 64)[3], 255, "{name} centre not opaque");
        }
        // Different names get different pictures (bar the odd hash collision).
        let pics: Vec<_> = ["david", "go-teams", "jon", "lili", "mveek"]
            .iter()
            .map(|n| avatar::generate(n, 1).rgba)
            .collect();
        for i in 0..pics.len() {
            for j in i + 1..pics.len() {
                assert_ne!(pics[i], pics[j], "names {i} and {j} collided");
            }
        }
    }

    #[test]
    fn any_worktree_dir_gets_an_avatar() {
        let mut app = board_app();
        app.agents[0].cwd = "/app/brand-new-dir".into();
        let lines = render(&mut app, 200, 40);
        let row = card_line_of(&lines, "Review mveek").unwrap();
        assert!(
            has_avatar(app.placements(), "brand-new-dir", 5, row as u16, 4, 2),
            "brand-new-dir: no picture at row {row}: {:?}",
            app.placements()
        );
    }

    #[test]
    fn go_teams_worktree_has_an_avatar() {
        // The session running in /app/go-teams is keyed "go-teams" by cwd
        // base; with generated pictures every dir name gets one.
        let mut app = board_app();
        app.agents[0].cwd = "/app/go-teams".into();
        let lines = render(&mut app, 200, 40);
        let row = card_line_of(&lines, "Review mveek").unwrap();
        assert!(
            has_avatar(app.placements(), "go-teams", 5, row as u16, 4, 2),
            "go-teams: no picture at row {row}: {:?}",
            app.placements()
        );
    }

    #[test]
    fn half_blocks_draw_when_kitty_is_off() {
        let mut app = board_app();
        let lines = render(&mut app, 120, 40);
        let row = card_line_of(&lines, "Review mveek").unwrap();
        // The 4x2 avatar occupies the first 4 content cells of the card rows.
        assert!(lines[row].contains('▀'));
        assert!(lines[row + 1].contains('▀'));
    }
}
