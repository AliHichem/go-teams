//! Shows the running omp sessions in two modes. The board view is the default:
//! a top bar, a kanban row of state lanes, then three panes: agents, the
//! selected session's conversation as chat, and the selected session's
//! details. The list view has the session list on the left and the selected
//! session's details and conversation on the right. Tab switches between them.
//! Terminals narrower than [STACK_BELOW] stack the board panes. The feed is
//! polled, so sessions appear and exit, and new transcript messages appear,
//! without a restart.

mod avatar;
mod kitty;
mod text;
mod view;

use std::io;
use std::time::{Duration, Instant, SystemTime};

use ratatui::crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
};
use ratatui::style::{Color, Modifier, Style};
use ratatui::Frame;

use crate::board::{self, Column};
use crate::feed::Feed;
use crate::model::{self, Agent};
use avatar::{Avatar, Placement};

/// Time between feed polls.
pub const POLL_EVERY: Duration = Duration::from_millis(500);
/// List view left pane width cap, columns.
const MAX_LIST: i32 = 40;
/// Board panes stack vertically narrower than this, columns.
const STACK_BELOW: i32 = 100;
/// Board agents pane width cap, columns.
const AGENTS_W: i32 = 40;
/// Board session details pane width cap, columns.
const SESSION_W: i32 = 36;
const HINTS_BOARD: &str = "[Tab] Switch Pane  [^/v] Navigate  [c] Chat  [q] Quit";
const HINTS_CHAT: &str = "[^/v] Scroll  [c/esc] Leave chat  [Tab] Switch Pane  [q] Quit";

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

    pub(super) fn sel(self) -> Style {
        if self.colour {
            Style::default().add_modifier(Modifier::REVERSED)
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
            Style::default().fg(Color::Indexed(c)).add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        }
    }

    pub(super) fn border(self) -> Style {
        Style::default()
    }

    pub(super) fn focus_border(self) -> Style {
        self.fg(6)
    }
}

/// Shows the feed until the user quits. The board is the starting view.
pub fn run(feed: Feed) -> io::Result<()> {
    let pics = avatar::load();
    let mut terminal = ratatui::try_init()?;
    let mut app = App::new(feed, pics);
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
    kitty.upload(&app.pics)?;
    let mut next_poll = Instant::now() + POLL_EVERY;
    loop {
        if Instant::now() >= next_poll {
            app.refresh();
            next_poll = Instant::now() + POLL_EVERY;
        }
        terminal.draw(|frame| app.draw(frame))?;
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

/// The TUI's state: the feed, the folded agents, the selection and view mode.
pub struct App {
    feed: Feed,
    agents: Vec<Agent>,
    sel: usize,
    err: Option<String>,
    board_mode: bool,
    chat_focus: bool,
    /// Messages scrolled back from the newest.
    chat_back: usize,
    pics: Vec<Avatar>,
    kitty: bool,
    styles: Styles,
    placements: Vec<Placement>,
}

impl App {
    /// A board view over `feed`, with the pictures decoded from the embedded
    /// PNGs.
    pub fn new(feed: Feed, pics: Vec<Avatar>) -> App {
        App {
            feed,
            agents: Vec::new(),
            sel: 0,
            err: None,
            board_mode: true,
            chat_focus: false,
            chat_back: 0,
            pics,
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
        match self.feed.poll() {
            Ok(()) => self.err = None,
            Err(e) => self.err = Some(e.to_string()),
        }
        self.agents = model::fold(self.feed.live(), SystemTime::now());
        self.sel = clamp(self.sel as isize, self.agents.len());
    }

    /// Handles a key press. Returns true when the user asked to quit.
    pub fn on_key(&mut self, key: KeyEvent) -> bool {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
            return true;
        }
        let plain = key.modifiers.is_empty();
        match key.code {
            KeyCode::Char('q') if plain => return true,
            KeyCode::Tab if plain => {
                self.board_mode = !self.board_mode;
                self.chat_focus = false;
            }
            KeyCode::Char('c') if plain && self.board_mode => {
                self.chat_focus = !self.chat_focus;
            }
            KeyCode::Esc if plain && self.board_mode => self.chat_focus = false,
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

    /// Up on the board: scrolls the chat back when it has focus, else moves the
    /// selection up. In the list view it always moves the selection.
    fn up_or_scroll(&mut self) {
        if self.board_mode && self.chat_focus {
            self.scroll(1);
        } else {
            self.move_sel(0, -1);
        }
    }

    /// Down on the board: scrolls the chat forward when it has focus, else
    /// moves the selection down. In the list view it always moves the selection.
    fn down_or_scroll(&mut self) {
        if self.board_mode && self.chat_focus {
            self.scroll(-1);
        } else {
            self.move_sel(0, 1);
        }
    }

    /// Draws the current view into `frame`.
    pub fn draw(&mut self, frame: &mut Frame) {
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

    /// Moves the chat back (dir > 0, older messages) or forward (dir < 0)
    /// within the selected session's messages.
    fn scroll(&mut self, dir: isize) {
        if self.agents.is_empty() {
            return;
        }
        let last = self.agents[self.sel]
            .session
            .records
            .len()
            .saturating_sub(1);
        self.chat_back = clamp(self.chat_back as isize + dir, last + 1);
    }

    /// Shifts the selection. In the list view only rows move. On the board,
    /// rows move within the lane and columns skip empty lanes. A new selection
    /// shows the newest messages again.
    fn move_sel(&mut self, dc: isize, dr: isize) {
        if !self.board_mode {
            if dr != 0 {
                self.sel = clamp(self.sel as isize + dr, self.agents.len());
            }
            return;
        }
        let cols = board::columns(&self.agents);
        let Some((mut c, mut r)) = self.board_pos(&cols) else {
            return;
        };
        if dc != 0 {
            let mut next = c as isize + dc;
            while next >= 0 && (next as usize) < cols.len() {
                let n = cols[next as usize].agents.len();
                if n > 0 {
                    c = next as usize;
                    r = r.min(n - 1);
                    break;
                }
                next += dc;
            }
        }
        if dr != 0 {
            r = clamp(r as isize + dr, cols[c].agents.len());
        }
        let next_sel = cols[c].agents[r];
        if self.sel != next_sel {
            self.chat_back = 0;
        }
        self.sel = next_sel;
    }

    /// The lane and row of the selected session, or None if the selection is
    /// in no lane.
    fn board_pos(&self, cols: &[Column]) -> Option<(usize, usize)> {
        for (c, col) in cols.iter().enumerate() {
            for (r, &i) in col.agents.iter().enumerate() {
                if i == self.sel {
                    return Some((c, r));
                }
            }
        }
        None
    }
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
    use crate::sessions::{Record, Session};
    use crate::status::State;
    use chrono::{TimeZone, Utc};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    fn agent(name: &str, key: &str, pid: u32, cwd: &str, state: State) -> Agent {
        Agent {
            key: key.into(),
            pid,
            cwd: cwd.into(),
            name: name.into(),
            state,
            session: Session::default(),
        }
    }

    /// A board of three sessions, one per worktree dir that has an avatar.
    fn board_app() -> App {
        let mut app = App::new(Feed::new("/proc", ""), avatar::load());
        app.agents = vec![
            agent("Review mveek", "s1", 1, "/app/x/mveek", State::Working),
            agent("Review jon", "s2", 2, "/app/x/jon", State::Waiting),
            agent("Review lili", "s3", 3, "/app/x/lili", State::Idle),
        ];
        app.board_mode = true;
        app.styles = Styles::new(true);
        app.kitty = false;
        app
    }

    /// Draws the app into an off-screen terminal and returns its text lines.
    fn render(app: &mut App, w: u16, h: u16) -> Vec<String> {
        let backend = TestBackend::new(w, h);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| app.draw(frame)).unwrap();
        let buf = terminal.backend().buffer();
        (0..h)
            .map(|y| {
                (0..w)
                    .map(|x| buf.cell((x, y)).map(|c| c.symbol()).unwrap_or(" "))
                    .collect::<String>()
            })
            .collect()
    }

    /// The index of the first line whose text contains `sub`.
    fn line_of(lines: &[String], sub: &str) -> Option<usize> {
        lines.iter().position(|l| l.contains(sub))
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
    fn agent_avatars_sit_on_their_cards() {
        let mut app = board_app();
        let lines = render(&mut app, 120, 40);
        for (dir, name) in [("mveek", "Review mveek"), ("jon", "Review jon"), ("lili", "Review lili")] {
            let Some(row) = line_of(&lines, name) else {
                panic!("{dir}: card line {name:?} not drawn");
            };
            assert!(
                has_avatar(
                    app.placements(),
                    dir,
                    1,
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
    fn chat_avatar_sits_on_agent_bubble() {
        let mut app = board_app();
        app.agents[0].session.records = std::rc::Rc::new(vec![Record {
            time: Some(Utc.with_ymd_and_hms(2026, 12, 23, 2, 0, 0).unwrap().fixed_offset()),
            role: "assistant".into(),
            text: "hello".into(),
        }]);
        let lines = render(&mut app, 120, 40);
        let row = line_of(&lines, "02:00:00").expect("bubble head not drawn");
        assert!(lines[row].contains("mveek"));
        assert!(
            has_avatar(
                app.placements(),
                "mveek",
                81,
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
        for w in [120u16, 90u16] {
            let mut app = board_app();
            let lines = render(&mut app, w, 40);
            for (i, l) in lines.iter().enumerate() {
                assert!(
                    text::display_width(l) <= w as usize,
                    "width {w}: line {i} is {} cells wide",
                    text::display_width(l)
                );
            }
            assert!(lines.iter().any(|l| l.contains("AGENTS [3]")), "width {w}: no top bar");
            assert!(
                lines.iter().any(|l| l.contains("CONVERSATION: Review mveek <-> team")),
                "width {w}: no chat header"
            );
            assert!(
                lines.iter().any(|l| l.contains("Send message to active group...")),
                "width {w}: no input line"
            );
            assert!(
                lines.iter().any(|l| l.contains("SESSION Review mveek")),
                "width {w}: no session pane"
            );
            assert!(
                lines.iter().any(|l| l.contains("Switch Pane")),
                "width {w}: no hints"
            );
        }
        // The narrow layout collapses the kanban to one line of lane counts.
        let mut app = board_app();
        let narrow = render(&mut app, 90, 40);
        assert!(narrow[1].contains("Working (1) · Waiting (1) · Idle (1)"));
        // The wide layout draws a bordered lane per state.
        let mut app = board_app();
        let wide = render(&mut app, 120, 40);
        assert!(wide.iter().any(|l| l.contains("Working (1)")));
        assert!(wide.iter().any(|l| l.contains("Waiting (1)")));
        assert!(wide.iter().any(|l| l.contains("Idle (1)")));
    }

    #[test]
    fn list_view_draws_sessions_and_details() {
        let mut app = board_app();
        app.board_mode = false;
        app.sel = 1;
        let lines = render(&mut app, 120, 30);
        assert!(lines.iter().any(|l| l.contains("Review jon")));
        assert!(lines.iter().any(|l| l.contains("state waiting   pid 2")));
        assert!(lines.iter().any(|l| l.contains("conversation (0)")));
    }

    #[test]
    fn keys_switch_views_toggle_chat_and_quit() {
        let mut app = board_app();
        let press = |app: &mut App, code: KeyCode| {
            app.on_key(KeyEvent::new(code, KeyModifiers::NONE))
        };
        // Tab switches to list view and drops chat focus.
        app.chat_focus = true;
        assert!(!press(&mut app, KeyCode::Tab));
        assert!(!app.board_mode);
        assert!(!app.chat_focus);
        // Tab back; c toggles chat focus; esc leaves it.
        assert!(!press(&mut app, KeyCode::Tab));
        assert!(app.board_mode);
        assert!(!press(&mut app, KeyCode::Char('c')));
        assert!(app.chat_focus);
        assert!(!press(&mut app, KeyCode::Esc));
        assert!(!app.chat_focus);
        // In the list view, down moves the selection.
        press(&mut app, KeyCode::Tab);
        assert!(!press(&mut app, KeyCode::Down));
        assert_eq!(app.sel, 1);
        // q and ctrl+c quit.
        assert!(press(&mut app, KeyCode::Char('q')));
        assert!(app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)));
    }

    #[test]
    fn chat_scroll_clamps_and_resets_on_selection_change() {
        let mut app = board_app();
        app.agents[0].session.records = std::rc::Rc::new(vec![
            Record { time: None, role: "user".into(), text: "one".into() },
            Record { time: None, role: "assistant".into(), text: "two".into() },
        ]);
        app.chat_focus = true;
        app.scroll(5);
        assert_eq!(app.chat_back, 1);
        app.scroll(-5);
        assert_eq!(app.chat_back, 0);
        app.chat_back = 1;
        // Moving to the next lane resets the scroll position.
        app.move_sel(1, 0);
        assert_eq!(app.sel, 1);
        assert_eq!(app.chat_back, 0);
        // Down stays in the lane; a one-agent lane keeps the selection.
        app.move_sel(0, 1);
        assert_eq!(app.sel, 1);
    }

    #[test]
    fn bubble_emits_sender_colour_when_colour_is_on() {
        let app = board_app();
        let r = Record {
            time: Some(Utc.with_ymd_and_hms(2026, 12, 23, 2, 0, 0).unwrap().fixed_offset()),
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
    fn avatars_load_with_rounded_corners() {
        let pics = avatar::load();
        assert_eq!(pics.len(), 4);
        for p in &pics {
            assert_eq!((p.width, p.height), (128, 128), "{}", p.name);
            // Top-left pixel is outside the rounded corner, centre is opaque.
            assert_eq!(p.pixel(0, 0)[3], 0, "{} corner not transparent", p.name);
            assert_eq!(p.pixel(64, 64)[3], 255, "{} centre not opaque", p.name);
        }
        let names: Vec<&str> = pics.iter().map(|p| p.name).collect();
        assert_eq!(names, vec!["david", "jon", "lili", "mveek"]);
        let ids: std::collections::HashSet<u32> = pics.iter().map(|p| p.id).collect();
        assert_eq!(ids.len(), 4);
    }

    #[test]
    fn half_blocks_draw_when_kitty_is_off() {
        let mut app = board_app();
        let lines = render(&mut app, 120, 40);
        let row = line_of(&lines, "Review mveek").unwrap();
        // The 4x2 avatar occupies the first 4 content cells of the card rows.
        assert!(lines[row].contains('▀'));
        assert!(lines[row + 1].contains('▀'));
    }
}
