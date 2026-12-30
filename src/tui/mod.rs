//! Shows the running agent sessions: a top bar, then three panes (the
//! selectable agents list, each session a card (the selected one has a green
//! title); the selected session's conversation as chat;
//! and the selected session's details), with a full-width timeline of
//! every agent's activity underneath. Tab cycles keyboard focus between
//! the panes (the focused pane's border is highlighted); up/down then act
//! on the focused pane. Terminals narrower than [STACK_BELOW] stack the
//! panes. The feed is polled, so sessions appear and exit, and new
//! transcript messages appear, without a restart.

mod avatar;
mod icon;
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
/// Board panes stack vertically narrower than this, columns.
const STACK_BELOW: i32 = 100;
/// Board agents pane width cap, columns. The pane takes 40% of the width,
/// at most this many columns.
const AGENTS_W: i32 = 96;
/// Board session details pane width cap, columns; also the earlier-sessions selector's.
const SESSION_W: i32 = 36;
/// Earlier sessions shown in the selector; the rest scroll.
const HIST_VISIBLE: usize = 5;
const HINTS_BOARD: &str = "[Tab] Switch Section  [^/v] Navigate  [c] Conversation  [t] Tools  [a] Inactive subs  [n] Notify  [q] Quit";
const HINTS_CHAT: &str = "[^/v] Scroll  [{ }] Earlier  [Tab] Switch Section  [c/esc] Agents  [t] Tools  [a] Inactive subs  [n] Notify  [q] Quit";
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
/// `notify` turns on desktop notifications for waiting/done transitions.
pub fn run(feed: Feed, notify: bool) -> io::Result<()> {
    let mut terminal = ratatui::try_init()?;
    let mut app = App::new(feed, notify);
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
    loop {
        if Instant::now() >= next_poll {
            app.refresh();
            next_poll = Instant::now() + POLL_EVERY;
        }
        terminal.draw(|frame| app.draw(frame))?;
        // Uploads only pictures not uploaded yet (new agents appear on poll).
        kitty.upload(&app.pics)?;
        kitty.place(&app.placements, &app.pics)?;

        let timeout = next_poll.saturating_duration_since(Instant::now());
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
    /// Whether the chat shows tool results (toggled by `t`).
    show_tools: bool,
    /// Whether inactive (done/idle) subagents show in the agents pane
    /// (toggled by `a`); off by default so a busy session stays readable.
    show_inactive: bool,
    /// Whether waiting/done transitions send a desktop notification
    /// (`-notify` flag, toggled by `n`); off by default.
    notify: bool,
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
            show_tools: false,
            show_inactive: false,
            notify,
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
                if show || matches!(s.state, crate::status::State::Working | crate::status::State::Waiting) {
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
        let typed = !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        match key.code {
            KeyCode::Char('{') if typed => self.step_history(-1),
            KeyCode::Char('}') if typed => self.step_history(1),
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
            KeyCode::Left if plain => self.move_sel(-1, 0),
            KeyCode::Char('h') if plain => self.move_sel(-1, 0),
            KeyCode::Right if plain => self.move_sel(1, 0),
            KeyCode::Char('l') if plain => self.move_sel(1, 0),
            _ => {}
        }
        false
    }

    /// Up: scrolls the conversation chat back when Conversation has
    /// focus, or moves the selection up when Agents, Stats or Timeline
    /// has focus. (Earlier-sessions scrolling is via `{`/`}`.)
    fn up_or_scroll(&mut self) {
        match self.focus {
            Focus::Conversation => self.scroll(1),
            _ => self.move_sel(0, -1),
        }
    }

    /// Down: the forward counterpart of [`Self::up_or_scroll`].
    fn down_or_scroll(&mut self) {
        match self.focus {
            Focus::Conversation => self.scroll(-1),
            _ => self.move_sel(0, 1),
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
        for dir in dirs {
            if !self.pics.iter().any(|p| p.name == dir) {
                let id = (self.id_base << 24) | (self.pics.len() as u32 + 1);
                self.pics.push(avatar::generate(&dir, id));
            }
        }
        // Vendor icons before agent names, one picture per kind present.
        let mut kinds: Vec<crate::source::Kind> =
            self.agents.iter().map(|a| a.kind).collect();
        kinds.dedup();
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
    let under_master = |ag: &Agent| {
        !ag.is_master() && ag.master().is_some_and(|m| masters.contains(m))
    };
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
    use crate::transcript::{Record, Session};
    use crate::status::State;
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
        assert_eq!(again, keys.iter().map(|s| s.to_string()).collect::<Vec<_>>());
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
        let t = Utc.with_ymd_and_hms(2026, 12, 24, 0, 1, 0).unwrap().fixed_offset();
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
            // so the picture sits at col 7.
            assert!(
                has_avatar(
                    app.placements(),
                    dir,
                    7,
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
        // and the status badge rides on the title line itself.
        let row = card_line_of(&lines, "Review jon").unwrap();
        assert!(
            lines[row + 1].contains("/app/x/jon"),
            "no cwd under title: {:?}",
            lines[row + 1]
        );
        assert!(
            lines[row].contains("[◆ WAITING]"),
            "badge not on name line: {:?}",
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
    fn agents_pane_is_wider() {
        // 40% of the width, capped at AGENTS_W (96).
        for (w, want) in [(120u16, 48usize), (240u16, 96), (100u16, 40)] {
            let mut app = board_app();
            let lines = render(&mut app, w, 40);
            // The session pane's top-left corner sits right after the agents pane.
            let first = lines[0].chars().position(|c| c == '╭').unwrap();
            assert_eq!(first, want, "width {w}: agents pane width");
        }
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
        let rule_at = |lines: &[String]| {
            (2..stats).any(|r| lines[r].chars().nth(rule_col) == Some('│'))
        };
        assert!(!rule_at(&lines), "rule drawn although the cards fit");

        app.agents = (0..30)
            .map(|i| agent(&format!("A{i}"), &format!("k{i}"), i, "/app/x/a", State::Idle))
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
        // Status icons ride in the badges.
        let lines = render(&mut app, 120, 40);
        assert!(
            lines.iter().any(|l| l.contains("[● WORKING]")),
            "no working icon"
        );
        assert!(
            lines.iter().any(|l| l.contains("[◆ WAITING]")),
            "no waiting icon"
        );
        assert!(lines.iter().any(|l| l.contains("[○ IDLE]")), "no idle icon");
    }

    #[test]
    fn t_toggles_tool_results_in_chat() {
        let mut app = board_app();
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
        assert!(!hidden.iter().any(|l| l.contains("TOOLOUT")), "tool result shown while hidden");
        app.on_key(KeyEvent::new(KeyCode::Char('t'), KeyModifiers::NONE));
        let shown = render(&mut app, 120, 40);
        assert!(shown.iter().any(|l| l.contains("TOOLOUT")), "tool result hidden after t");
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
        app.agents[0].session.records = std::rc::Rc::new(vec![
            rec("user"),
            rec("toolResult"),
            rec("assistant"),
        ]);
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
        // The timeline sits right of the 48-column STATS pane, inside its
        // 4-column padding: the plot is 120 - 48 - 8 (padding) - 14 (gutter)
        // = 50 cells wide.
        let xb = view::tl_pos(
            now - Duration::from_secs(60),
            now - Duration::from_secs(600),
            now,
            50,
        );
        let cap_x = 48u16 + 4 + 14 + xb as u16; // stats pane + padding + gutter + plot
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
        // the agents pane's right border (col 47) or the timeline's (col 119).
        let mut app = board_app();
        let buf = render_buffer(&mut app, 120, 40);
        assert!(!thumb_on(&buf, 47, 1, 38), "agents thumb without overflow");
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
        assert!(thumb_on(&buf, 47, 1, 30), "no agents thumb on overflow");
        assert!(thumb_on(&buf, 119, 15, 30), "no timeline thumb on overflow");

        // A long conversation overflows the chat pane (right border col 119).
        let mut app = board_app();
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
        app.sess_back = 2;
        let buf = render_buffer(&mut app, 120, 40);
        assert!(thumb_on(&buf, 119, 1, 8), "no session thumb on overflow");
    }

    #[test]
    fn stats_pane_shows_model_usage_shares() {
        let mut app = board_app();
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
                .any(|l| l.contains("claude") && l.contains("75%")),
            "no 75% claude row"
        );
        assert!(
            lines
                .iter()
                .any(|l| l.contains("qwen3.7") && l.contains("25%")),
            "no 25% qwen row"
        );
        // The timeline next to it is borderless: its lane row does not start
        // with a border glyph at the pane's left edge (col 48).
        let buf = render_buffer(&mut app, 120, 40);
        let lane_row = lines
            .iter()
            .position(|l| l.contains("mveek") && l.contains('◖'))
            .unwrap() as u16;
        assert_ne!(buf.cell((48, lane_row)).unwrap().symbol(), "│");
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
    fn badges_and_models_align_in_fixed_columns() {
        let mut app = board_app();
        app.agents[0].model = "opencode-go/muse-ember-1.1".into();
        app.agents[1].model = "claude-haiku-5-5".into();
        let lines = render(&mut app, 200, 40);
        let col_of = |sub: &str| -> Option<usize> {
            lines.iter().find_map(|l| {
                let s = l.chars().take(90).collect::<String>();
                s.find(sub).map(|b| s[..b].chars().count())
            })
        };
        // Badges end at the same column on every card; models start together.
        // (Different badge widths shift the `[` itself; the model column is
        // what must line up exactly.)
        assert!(col_of("[●").is_some());
        assert!(col_of("[◆").is_some());
        let m0 = col_of("muse-ember").expect("muse model missing");
        let m1 = col_of("claude-haiku").expect("claude model missing");
        assert_eq!(m0, m1, "model starts differ: {m0} vs {m1}");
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
            let dimmed = (0..40u16).flat_map(|y| (0..120u16).map(move |x| (x, y))).any(|(x, y)| {
                buf.cell((x, y))
                    .is_some_and(|c| c.modifier.contains(Modifier::DIM) && matches!(c.style().bg, Some(Indexed(i)) if i == want))
            });
            dimmed
        };
        assert!(is_dimmed_fill(&mut app), "timeline fill not dimmed (hue lost?) while Agents focused");
        app.focus = Focus::Timeline;
        assert!(!is_dimmed_fill(&mut app), "timeline fill dimmed while Timeline focused");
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
            card_line_of(&lines, "muse-ember-1.1").is_some(),
            "sub model not drawn on its row"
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
    fn braces_show_earlier_transcripts_and_return_to_live() {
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
        assert!(!app.on_key(KeyEvent::new(KeyCode::Char('}'), KeyModifiers::SHIFT)));
        assert_eq!(app.conversation().records[0].text, "earlier prompt");
        assert_eq!(app.labels[&app.earlier[0].path], "earlier prompt");
        app.on_key(KeyEvent::new(KeyCode::Char('{'), KeyModifiers::SHIFT));
        assert_eq!(app.hist_sel, None);
        assert_eq!(app.conversation().path, live);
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
            has_avatar(app.placements(), "brand-new-dir", 3, row as u16, 4, 2),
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
            has_avatar(app.placements(), "go-teams", 3, row as u16, 4, 2),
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
