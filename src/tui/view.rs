//! Rendering. The board view: a top bar, the agents pane (each agent a
//! selectable card, the selected one's title in green, with each agent's
//! subagents as a subtree under its card), one bordered
//! session pane (the worktree's earlier sessions on the left and the session's
//! details on the right of a rule in its top band, the conversation below the
//! rule), plus a full-width TIMELINE pane underneath with one lane per agent
//! that has records. Tab cycles keyboard focus between the panes (the
//! earlier-sessions list is one of them); the focused pane's border is
//! highlighted.

use std::time::{Duration, SystemTime};

use chrono::Local;
use ratatui::layout::{Margin, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Borders, Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState,
};
use ratatui::Frame;

use super::avatar::{
    self, Placement, Slot, AVATAR_COLS, AVATAR_ROWS, MINI_AVATAR_COLS, MINI_AVATAR_ROWS,
};
use super::icon::{self, ICON_COLS, ICON_ROWS};
use super::kanban::{self, Status as TicketStatus};
use super::text::{clip, display_width, fnv1a, one_line, preview, stamp, stamp_system, wrap};
use super::{
    App, Focus, SessionTab, AGENTS_MIN_W, AGENTS_W, HINTS_BOARD, HINTS_CHAT, HINTS_KANBAN,
    HINTS_STATS, HINTS_TIMELINE, HIST_VISIBLE, SESSION_W, STACK_BELOW,
};
use crate::model::Agent;
use crate::status::State;
use crate::transcript::Record;

/// Colours a sender's name and bubble border take. A name keeps its colour
/// across runs.
const NAME_COLOURS: [u8; 12] = [2, 3, 4, 5, 6, 1, 9, 10, 11, 12, 13, 14];

/// Height of one agent card in the agents pane: two content rows (state
/// icon at the card's left edge, then name, cwd). Cards stack with no gap.
const CARD_H: i32 = 2;
/// Padding inside every bordered pane's border, columns on each side.
const PANE_PAD_X: u16 = 2;
/// Padding inside every bordered pane's border, rows at the top and bottom.
const PANE_PAD_Y: u16 = 1;
/// Content inset of a bordered box: its border plus the pad. The agents pane
/// is inset this way too, without drawing the border or a box title.
const BOX_PAD_X: u16 = PANE_PAD_X + 1;
const BOX_PAD_Y: u16 = PANE_PAD_Y + 1;
/// Rows a bordered pane takes besides its content: the two borders and the
/// padding rows above and below.
const PANE_CHROME_H: i32 = 2 + 2 * PANE_PAD_Y as i32;
/// Columns a bordered pane takes besides its content: the two borders and
/// the padding columns on each side.
const PANE_CHROME_W: i32 = 2 + 2 * PANE_PAD_X as i32;
/// Detail rows the session details list (see `session_rows`).
const SESSION_ROWS: i32 = 9;
/// Columns the state icon takes at the left edge of an agent card or sub
/// row: the one-cell glyph plus its separating space.
const STATUS_COL_W: i32 = 2;
/// Braille spinner frames for working agents, one cell each: ora's
/// `dots2` spinner (cli-spinners), full-block braille dots.
const SPINNER: [&str; 8] = ["⣾", "⣽", "⣻", "⢿", "⡿", "⣟", "⣯", "⣷"];
/// Renders the app's current view into `frame` and returns the avatar
/// placements of the frame.
pub(super) fn render(app: &App, frame: &mut Frame) -> Vec<Placement> {
    let imgs = board_view(app, frame);
    dim_unfocused(app, frame);
    imgs
}

/// The four big sections and which focus belongs to each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    Agents,
    Conversation,
    Stats,
    Timeline,
}

impl Section {
    fn of(focus: Focus) -> Section {
        match focus {
            Focus::Agents => Section::Agents,
            Focus::Conversation => Section::Conversation,
            Focus::Stats => Section::Stats,
            Focus::Timeline => Section::Timeline,
        }
    }
}

/// How much of a section's colour the unfocused dim keeps (25%).
const DIM_KEEP: u8 = 64;

/// Fades a colour toward black by scaling to `DIM_KEEP`%, following
/// mveek's `fade_color`: RGB foregrounds are scaled; named, indexed and
/// `Reset` colours are returned unchanged — the terminal maps them through
/// its own palette, so remapping them to fixed values would shift hues.
/// Unfocused cells also get `Modifier::DIM` (SGR-2), which the terminal
/// applies itself. Backgrounds fade the same way when they are RGB.
fn dim_color(c: ratatui::style::Color) -> ratatui::style::Color {
    use ratatui::style::Color::*;
    match c {
        Rgb(r, g, b) => {
            let s = |v: u8| ((v as u16 * DIM_KEEP as u16) / 255) as u8;
            Rgb(s(r), s(g), s(b))
        }
        other => other,
    }
}

/// Dims every cell of `area`: RGB colours scale toward black, and every
/// cell gets `Modifier::DIM` so the terminal faints indexed/named colours
/// itself without hue shifts.
fn dim_rect(frame: &mut Frame, area: Rect) {
    let buf = frame.buffer_mut();
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_fg(dim_color(cell.fg));
                cell.set_bg(dim_color(cell.bg));
                cell.modifier.insert(ratatui::style::Modifier::DIM);
            }
        }
    }
}

/// Dims the three unfocused sections (RGB scaled, `DIM` modifier), leaving
/// the focused section (and the hints/error lines) untouched. Stats has
/// no focus of its own, so it dims whenever any other section is focused.
fn dim_unfocused(app: &App, frame: &mut Frame) {
    let area = frame.area();
    let width = area.width as i32;
    let height = area.height as i32;
    if width == 0 || height == 0 {
        return;
    }
    let err_h = if app.err.is_some() { 1 } else { 0 };
    let tl_h = timeline_height(app, height);
    let body_h = (height - 1 - err_h - tl_h).max(6);
    let (agent_w, agents_h) = agents_pane(app, width, body_h);
    let stats_w = if width >= STACK_BELOW {
        agent_w
    } else if width >= 64 {
        (width / 4).clamp(24, 36)
    } else {
        0
    };
    let focused = Section::of(app.focus);
    let stacked = width < STACK_BELOW;
    let agents_rect = if stacked {
        rect(0, 0, width, agents_h)
    } else {
        rect(0, 0, agent_w, body_h)
    };
    let conv_rect = if stacked {
        rect(0, agents_h, width, body_h - agents_h)
    } else {
        rect(agent_w, 0, width - agent_w, body_h)
    };
    let stats_rect = rect(0, body_h, stats_w, tl_h);
    let tl_rect = rect(stats_w, body_h, width - stats_w, tl_h);
    for (sec, r) in [
        (Section::Agents, agents_rect),
        (Section::Conversation, conv_rect),
        (Section::Stats, stats_rect),
        (Section::Timeline, tl_rect),
    ] {
        if sec != focused && r.width > 0 && r.height > 0 {
            dim_rect(frame, r);
        }
    }
}

/// The border style for a pane: highlighted while it has keyboard focus.
fn pane_border(app: &App, pane: Focus) -> Style {
    if app.focus == pane {
        app.styles.focus_border()
    } else {
        app.styles.border()
    }
}

/// Draws a vertical scrollbar on the border column at `x`, spanning the
/// pane's inner rows `y..y+h`. Nothing is drawn when the content fits.
fn vscroll(
    app: &App,
    frame: &mut Frame,
    x: i32,
    y: i32,
    h: i32,
    pane: Focus,
    content: usize,
    viewport: usize,
    position: usize,
) {
    if content <= viewport || viewport == 0 || h < 2 {
        return;
    }
    let thumb = if app.focus == pane {
        app.styles.focus_border()
    } else {
        app.styles.fg(7)
    };
    let sb = Scrollbar::new(ScrollbarOrientation::VerticalRight)
        .thumb_symbol("█")
        .track_symbol(Some("│"))
        .begin_symbol(None)
        .end_symbol(None)
        .thumb_style(thumb)
        .track_style(pane_border(app, pane));
    let mut state = ScrollbarState::new(content)
        .position(position)
        .viewport_content_length(viewport);
    frame.render_stateful_widget(sb, rect(x, y, 1, h), &mut state);
}

/// Draws the top bar, the three panes, the error line when there is one, and
/// the key hints. Also returns the agent pictures.
fn board_view(app: &App, frame: &mut Frame) -> Vec<Placement> {
    let width = frame.area().width as i32;
    let height = frame.area().height as i32;
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let err_h = if app.err.is_some() { 1 } else { 0 };
    let tl_h = timeline_height(app, height);
    let body_h = (height - 1 - err_h - tl_h).max(6); // the hints take one line

    // Bottom row: the STATS pane on the left, the borderless timeline
    // filling the rest. On narrow terminals the stats pane gives way.
    // Wide: the stats pane is as wide as the agents pane. Narrow: a
    // quarter of the width, and none under 64 columns.
    let stats_w = if width >= STACK_BELOW {
        agents_pane(app, width, body_h).0
    } else if width >= 64 {
        (width / 4).clamp(24, 36)
    } else {
        0
    };
    let mut placements = body(app, frame, 0, body_h);
    if stats_w > 0 {
        stats_pane(app, frame, 0, body_h, stats_w, tl_h);
    }
    placements.extend(timeline_pane(
        app,
        frame,
        stats_w,
        body_h,
        width - stats_w,
        tl_h,
    ));
    if let Some(err) = &app.err {
        draw_line(
            frame,
            rect(0, body_h + tl_h, width, 1),
            err_line(app, err, width),
        );
    }
    let hints = match app.focus {
        Focus::Conversation if app.tab == SessionTab::Kanban => HINTS_KANBAN,
        Focus::Conversation => HINTS_CHAT,
        Focus::Stats => HINTS_STATS,
        Focus::Timeline => HINTS_TIMELINE,
        Focus::Agents => HINTS_BOARD,
    };
    draw_line(
        frame,
        rect(0, height - 1, width, 1),
        Line::from(clip(hints, width)),
    );
    placements
}

/// Draws the agents pane and the session pane in h lines, starting at line
/// `top`: the agents pane beside the session pane, or stacked (agents, session
/// pane) when the terminal is narrow. Also returns the agent and conversation
/// pictures.
fn body(app: &App, frame: &mut Frame, top: i32, h: i32) -> Vec<Placement> {
    let width = frame.area().width as i32;
    let (agent_w, agents_h) = agents_pane(app, width, h);
    let mut imgs = Vec::new();
    if width < STACK_BELOW {
        // The session pane keeps what is left; the agents pane yields first.
        imgs.extend(agent_pane(app, frame, 0, top, width, agents_h));
        imgs.extend(session_pane(
            app,
            frame,
            0,
            top + agents_h,
            width,
            h - agents_h,
        ));
        return imgs;
    }
    imgs.extend(agent_pane(app, frame, 0, top, agent_w, agents_h));
    imgs.extend(session_pane(app, frame, agent_w, top, width - agent_w, h));
    imgs
}

/// The height of the top band of the session pane (the selector's title and
/// HIST_VISIBLE rows, and the details' rows) in a pane h lines tall: at most a
/// quarter of the pane's content so the conversation keeps its room.
fn session_band_h(h: i32) -> i32 {
    (1 + HIST_VISIBLE as i32).min((h - PANE_CHROME_H) / 4)
}

/// The session pane at (x, y), w x h: one rounded box headed by the
/// Kanban/Conversation tab bar. The kanban tab fills the box with the
/// project board; the conversation tab holds the earlier sessions (left
/// of the top band) and the selected session's details (right of it),
/// with the conversation below them. The parts are separated by padding
/// only, with no inner rules. The box is highlighted while any of its
/// parts has focus. Its content is inset by the same padding as every
/// other bordered pane. Returns the conversation's pictures.
fn session_pane(app: &App, frame: &mut Frame, x: i32, y: i32, w: i32, h: i32) -> Vec<Placement> {
    if w < PANE_CHROME_W + 2 || h < 12 {
        return Vec::new();
    }
    let (pad_x, pad_y) = (PANE_PAD_X as i32, PANE_PAD_Y as i32);
    let band = session_band_h(h);
    let sel_w = SESSION_W.min((w - 2) / 3);
    let div = x + 1 + sel_w; // column where the details start, past the earlier sessions
    let top = y + 1 + pad_y; // first row of the tab bar, then the top band

    let focused = app.focus == Focus::Conversation;
    let border = if focused {
        app.styles.focus_border()
    } else {
        app.styles.border()
    };
    let area = rect(x, y, w, h).intersection(frame.area());
    frame.render_widget(
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(border),
        area,
    );
    // Tab bar: the kanban board, or the conversation it replaces.
    let inner_w = w - PANE_CHROME_W;
    draw_line(frame, rect(x + 1 + pad_x, top, inner_w, 1), tab_bar(app));
    if app.tab == SessionTab::Kanban {
        let body_top = top + 2;
        let body_h = (y + h - 1 - pad_y) - body_top;
        return kanban_pane(app, frame, rect(x + 1 + pad_x, body_top, inner_w, body_h));
    }
    let top = top + 2;
    let gap = top + band + pad_y; // blank row between the top band and the conversation
    let chat_top = gap + 1 + pad_y; // row of the conversation's header
    let chat_h = (y + h - 1 - pad_y) - chat_top; // up to the bottom padding
    let sel_tw = (sel_w - 2 * pad_x).max(0);
    frame.render_widget(
        Paragraph::new(history_rows(app, sel_tw, band)),
        rect(x + 1 + pad_x, top, sel_tw, band),
    );
    let det_x = div + 1 + pad_x;
    let det_tw = (x + w - 1 - pad_x - det_x).max(0);
    frame.render_widget(
        Paragraph::new(session_rows(app, det_tw, band)),
        rect(det_x, top, det_tw, band),
    );
    vscroll(
        app,
        frame,
        x + w - 1,
        top,
        band,
        Focus::Conversation,
        SESSION_ROWS as usize,
        band.max(0) as usize,
        app.sess_back,
    );

    let chat_tw = w - PANE_CHROME_W;
    let (bubbles, mut slots, first_shown, shown, total) = chat_rows(app, chat_tw, chat_h - 2);
    let mut rows = Vec::with_capacity(bubbles.len() + 2);
    rows.push(chat_header(app));
    rows.extend(bubbles);
    rows.push(Line::from(Span::styled(
        clip("Send message to active group...", chat_tw),
        app.styles.dim(),
    )));
    // Slots are relative to the box's inner corner (avatar::place adds one);
    // shift them past the padding, the top band, the rule and the header.
    for s in &mut slots {
        s.x += pad_x;
        s.y += chat_top - y;
    }
    frame.render_widget(
        Paragraph::new(rows),
        rect(x + 1 + pad_x, chat_top, chat_tw, chat_h),
    );
    vscroll(
        app,
        frame,
        x + w - 1,
        chat_top,
        chat_h,
        Focus::Conversation,
        total,
        shown,
        first_shown,
    );
    avatar::place(&slots, x, y, w, h, &app.pics)
}

/// The session-pane tab bar: block pills, the active one cyan, the rest
/// grey, switched with `{`/`}`.
fn tab_bar(app: &App) -> Line<'static> {
    let mut spans = Vec::new();
    for (i, tab) in [SessionTab::Kanban, SessionTab::Conversation]
        .iter()
        .enumerate()
    {
        if i > 0 {
            spans.push(Span::raw(" "));
        }
        let style = if app.tab == *tab {
            app.styles.tab_active()
        } else {
            app.styles.tab_inactive()
        };
        spans.push(Span::styled(format!(" {} ", tab.label()), style));
    }
    Line::from(spans)
}

/// Ticket stamp for a card's eyebrow row, seconds dropped (`MM-DD HH:MM`):
/// close time for tombstones, start for earlier sessions, empty when
/// neither is known.
fn ticket_stamp(t: &kanban::Ticket) -> String {
    let full = if let Some(at) = t.closed_at {
        stamp_system(Some(at))
    } else {
        match &t.started {
            Some(s) => stamp(Some(s)),
            None => return String::new(),
        }
    };
    full.chars().take(11).collect()
}

/// Height of the tallest bordered kanban card, borders included: eyebrow,
/// a two-row title and the model/icon row. One-line titles make a card
/// one row shorter; cards stack with no blank row between them.
const KANBAN_CARD_H: u16 = 6;

/// Wrap width for a card title in a `w`-wide column: inside the border
/// and padding, past the mini avatar and the selected marker.
fn ticket_title_wrap_w(w: u16, selected: bool) -> i32 {
    let tw = w.saturating_sub(4) as i32;
    let indent = if selected { 2 } else { 0 };
    (tw - (MINI_AVATAR_COLS as i32 + 1) - indent).max(1)
}

/// A card title wrapped over at most two rows, ellipsis on the second
/// when cut.
fn ticket_title_lines(t: &kanban::Ticket, wrap_w: i32) -> Vec<String> {
    let mut lines = wrap(&one_line(&t.title, 0), wrap_w);
    let cut = lines.len() > 2;
    lines.truncate(2);
    if cut {
        let last = lines.len() - 1;
        lines[last] = format!("{}…", clip(&lines[last], wrap_w - 1));
    }
    lines
}

/// Height of `t`'s bordered card in a `w`-wide column: borders, eyebrow,
/// title rows and the model/icon row.
fn kanban_card_h(t: &kanban::Ticket, w: u16, selected: bool) -> u16 {
    ticket_title_lines(t, ticket_title_wrap_w(w, selected)).len() as u16 + 4
}

/// One bordered ticket card at (x, y), `w` columns wide and
/// [`kanban_card_h`] rows tall: a dim project · agent eyebrow with the
/// stamp at its right, the agent's avatar before the title wrapped over at most
/// two rows, then a row holding the dim model name at the left and the
/// vendor icon at the right — the reference board's card anatomy, fed
/// only with fields a ticket has. The selected card gets a cyan border
/// and a green `▸` title. Returns the avatar and vendor-icon placements.
fn kanban_card(
    app: &App,
    frame: &mut Frame,
    t: &kanban::Ticket,
    x: u16,
    y: u16,
    w: u16,
    selected: bool,
    h: u16,
) -> Vec<Placement> {
    let border = if selected {
        app.styles.focus_border()
    } else {
        app.styles.dim()
    };
    let card = Rect::new(x, y, w, h);
    frame.render_widget(
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(border),
        card,
    );
    // One padding column inside the border on each side.
    let tx = x + 2;
    let tw = w.saturating_sub(4) as i32;
    if tw < 4 {
        return Vec::new();
    }
    let row = |dy: u16| Rect::new(tx, y + 1 + dy, tw as u16, 1);
    // Eyebrow: project, with the stamp right-aligned when it fits.
    let stamp = ticket_stamp(t);
    let stamp_w = display_width(&stamp);
    let eyebrow = if t.agent.is_empty() {
        format!("↑ {}", project_base(&t.project))
    } else {
        format!("↑ {} · {}", project_base(&t.project), t.agent)
    };
    let show_stamp = !stamp.is_empty() && (tw as usize) > stamp_w + 4;
    let eyebrow_w = if show_stamp {
        tw - stamp_w as i32 - 1
    } else {
        tw
    };
    let eyebrow = clip(&eyebrow, eyebrow_w);
    let mut spans = vec![Span::styled(eyebrow.clone(), app.styles.dim())];
    if show_stamp {
        let pad = (tw as usize - display_width(&eyebrow) - stamp_w) as u16;
        spans.push(Span::raw(" ".repeat(pad as usize)));
        spans.push(Span::styled(stamp, app.styles.dim()));
    }
    draw_line(frame, row(0), Line::from(spans));
    // Title: the agent's mini avatar (keyed by cwd base, as in the
    // conversation bubbles) before the first title row; both title rows
    // indent past it. The title wraps over at most two rows, ellipsis on
    // the second when cut.
    let avatar_w = MINI_AVATAR_COLS as i32 + 1;
    let title_lines = ticket_title_lines(t, ticket_title_wrap_w(w, selected));
    let title_style = if selected {
        app.styles.selected_title()
    } else {
        app.styles.bold()
    };
    for (i, line) in title_lines.iter().enumerate() {
        let text = if selected {
            format!("{} {line}", if i == 0 { "▸" } else { " " })
        } else {
            line.clone()
        };
        draw_line(
            frame,
            Rect::new(
                tx + avatar_w as u16,
                y + 2 + i as u16,
                (tw - avatar_w).max(0) as u16,
                1,
            ),
            Line::from(Span::styled(text, title_style)),
        );
    }
    // Model/icon row under the title: the model name in plain dim text
    // at the left, the vendor icon in the last cells at the right (one
    // gap cell before it).
    let pill_dy = 1 + title_lines.len() as u16;
    let avail = (tw as usize).saturating_sub(ICON_COLS as usize + 1);
    let mut spans: Vec<Span<'static>> = Vec::new();
    if !t.model.is_empty() {
        let mut text = t.model.clone();
        let mut text_w = display_width(&text);
        if text_w > avail {
            if avail >= 3 {
                text = format!("{}…", clip(&text, avail as i32 - 1));
                text_w = display_width(&text);
            } else {
                text_w = 0;
            }
        }
        if text_w > 0 {
            spans.push(Span::styled(text, app.styles.dim()));
        }
    }
    draw_line(frame, row(pill_dy), Line::from(spans));
    let mut imgs = avatar::place_in(
        &[Slot {
            name: crate::source::base(&t.cwd).to_string(),
            x: 0,
            y: 0,
            cols: MINI_AVATAR_COLS,
            rows: MINI_AVATAR_ROWS,
        }],
        tx as i32,
        (y + 2) as i32,
        tw,
        MINI_AVATAR_ROWS,
        &app.pics,
    );
    imgs.extend(avatar::place_in(
        &[Slot {
            name: icon::name(t.kind),
            x: tw - ICON_COLS,
            y: 0,
            cols: ICON_COLS,
            rows: ICON_ROWS,
        }],
        tx as i32,
        (y + 1 + pill_dy) as i32,
        tw,
        1,
        &app.pics,
    ));
    imgs
}

/// Base name of a ticket's project path, for card meta lines.
fn project_base(p: &str) -> &str {
    p.rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or(p)
}

/// The kanban board in `area`: a totals line, then OPEN / PENDING /
/// CLOSED columns of bordered cards across all projects (see
/// [`kanban_card`]). Each column windows around the selected card;
/// narrow columns or a short pane fall back to the compact two-line
/// cards (title, vendor icon + model · project · stamp on the meta row).
fn kanban_pane(app: &App, frame: &mut Frame, area: Rect) -> Vec<Placement> {
    if area.is_empty() || area.height < 3 || area.width < 12 {
        return Vec::new();
    }
    let projects: std::collections::HashSet<&str> =
        app.tickets.iter().map(|t| t.project.as_str()).collect();
    draw_line(
        frame,
        Rect::new(area.x, area.y, area.width, 1),
        Line::from(Span::styled(
            clip(
                &format!(
                    "{} tickets · {} projects",
                    app.tickets.len(),
                    projects.len()
                ),
                area.width as i32,
            ),
            app.styles.bold(),
        )),
    );
    if app.tickets.is_empty() {
        draw_line(
            frame,
            Rect::new(area.x, area.y + 2, area.width, 1),
            Line::from(Span::styled(
                clip("no sessions yet", area.width as i32),
                app.styles.dim(),
            )),
        );
        return Vec::new();
    }
    let mut imgs = Vec::new();
    let cols = kanban::columns(&app.tickets);
    let gap: u16 = 2;
    let col_w = ((area.width - 2 * gap) / 3).max(1);
    let cards_top = area.y + 2;
    let avail_h = (area.y + area.height).saturating_sub(cards_top);
    let compact = col_w < 14 || avail_h < 2 * (KANBAN_CARD_H + 1);
    let visible = if compact {
        (avail_h / 2).max(1) as usize
    } else {
        usize::MAX
    };
    for (i, status) in TicketStatus::ALL.iter().enumerate() {
        let x = area.x + i as u16 * (col_w + gap);
        let w = if i == 2 {
            area.x + area.width - x
        } else {
            col_w
        };
        let header_style = match status {
            TicketStatus::Open => app.styles.bold_fg(2),
            TicketStatus::Pending => app.styles.bold_fg(3),
            TicketStatus::Closed => app.styles.dim(),
        };
        draw_line(
            frame,
            Rect::new(x, area.y + 1, w, 1),
            Line::from(vec![
                Span::styled(status.as_str(), header_style),
                Span::styled(
                    clip(&format!(" [{}]", cols[i].len()), w as i32),
                    app.styles.dim(),
                ),
            ]),
        );
        if cols[i].is_empty() {
            draw_line(
                frame,
                Rect::new(x, cards_top, w, 1),
                Line::from(Span::styled(clip("(none)", w as i32), app.styles.dim())),
            );
            continue;
        }
        let sel_row = app
            .kanban_sel
            .as_deref()
            .and_then(|id| cols[i].iter().position(|t| t.id == id));
        // Full cards stack at their own heights with no gap; window
        // upward from the selected card so it stays fully visible.
        let heights: Vec<u16> = if compact {
            Vec::new()
        } else {
            cols[i]
                .iter()
                .map(|t| {
                    let sel = app.kanban_sel.as_deref() == Some(t.id.as_str());
                    kanban_card_h(t, w, sel)
                })
                .collect()
        };
        let start = if compact {
            match sel_row {
                Some(r) if r >= visible => r + 1 - visible,
                _ => 0,
            }
        } else {
            let mut start = sel_row.unwrap_or(0);
            if let Some(r) = sel_row {
                let mut used = heights[r];
                while start > 0 && used + heights[start - 1] <= avail_h {
                    used += heights[start - 1];
                    start -= 1;
                }
            }
            start
        };
        let mut y = cards_top;
        for (n, t) in cols[i].iter().enumerate().skip(start) {
            if compact && n - start >= visible {
                break;
            }
            if y >= area.y + area.height {
                break;
            }
            let selected = app.kanban_sel.as_deref() == Some(t.id.as_str());
            if compact {
                let title_style = if selected {
                    app.styles.selected_title()
                } else {
                    app.styles.bold()
                };
                // Mini avatar before the title, as on subagent rows.
                let title = if selected {
                    format!("▸ {}", t.title)
                } else {
                    t.title.clone()
                };
                let title = format!("{} {title}", " ".repeat(MINI_AVATAR_COLS as usize));
                draw_line(
                    frame,
                    Rect::new(x, y, w, 1),
                    Line::from(Span::styled(clip(&title, w as i32), title_style)),
                );
                imgs.extend(avatar::place_in(
                    &[Slot {
                        name: crate::source::base(&t.cwd).to_string(),
                        x: 0,
                        y: 0,
                        cols: MINI_AVATAR_COLS,
                        rows: MINI_AVATAR_ROWS,
                    }],
                    x as i32,
                    y as i32,
                    w as i32,
                    1,
                    &app.pics,
                ));
                if y + 1 < area.y + area.height {
                    // Vendor icon in the first cells of the meta row; the
                    // model (when present) is its text, not the kind name.
                    let mut meta = if t.model.is_empty() {
                        project_base(&t.project).to_string()
                    } else {
                        format!("{} · {}", t.model, project_base(&t.project))
                    };
                    if !t.agent.is_empty() {
                        meta = format!("{meta} · {}", t.agent);
                    }
                    let when = ticket_stamp(t);
                    if !when.is_empty() {
                        meta = format!("{meta} · {when}");
                    }
                    let text = format!("{} {meta}", " ".repeat(ICON_COLS as usize));
                    draw_line(
                        frame,
                        Rect::new(x, y + 1, w, 1),
                        Line::from(Span::styled(clip(&text, w as i32), app.styles.dim())),
                    );
                    imgs.extend(avatar::place_in(
                        &[Slot {
                            name: icon::name(t.kind),
                            x: 0,
                            y: 0,
                            cols: ICON_COLS,
                            rows: ICON_ROWS,
                        }],
                        x as i32,
                        (y + 1) as i32,
                        w as i32,
                        1,
                        &app.pics,
                    ));
                }
            } else {
                let h = heights[n];
                if y + h > area.y + area.height {
                    break;
                }
                imgs.extend(kanban_card(app, frame, t, x, y, w, selected, h));
            }
            y += if compact { 2 } else { heights[n] };
        }
    }
    imgs
}

/// Columns the agents pane needs for the longest name-plus-model row
/// (cards and sub rows), including the box insets, so the pane can shrink
/// to its content and hand the rest to the session pane.
fn agents_need(app: &App) -> i32 {
    fn sub_need(s: &crate::model::Sub, depth: i32) -> i32 {
        let model = model_initials(&s.model);
        let reserve = if model.is_empty() {
            0
        } else {
            2 + display_width(&model) as i32
        };
        let row = AVATAR_COLS as i32
            + 3
            + 2 * depth
            + MINI_AVATAR_COLS as i32
            + 1
            + 2 * depth
            + display_width(&s.name) as i32
            + reserve;
        row.max(
            s.subs
                .iter()
                .map(|c| sub_need(c, depth + 1))
                .max()
                .unwrap_or(0),
        )
    }
    let cards = app
        .agents
        .iter()
        .map(|ag| {
            let model = model_initials(&ag.model);
            let reserve = if model.is_empty() {
                0
            } else {
                2 + display_width(&model) as i32
            };
            // 4 columns of grouped-card indent, whether grouped or not.
            let row = 4
                + STATUS_COL_W
                + AVATAR_COLS as i32
                + ICON_COLS as i32
                + 2
                + display_width(&ag.name) as i32
                + reserve;
            row.max(ag.subs.iter().map(|s| sub_need(s, 0)).max().unwrap_or(0))
        })
        .max()
        .unwrap_or(0);
    2 * BOX_PAD_X as i32 + cards
}

/// The width and height of the agents pane in a board body h lines tall.
/// Wide terminals cap it at 40% of the width and AGENTS_W columns, shrink
/// it to the longest card's content (see [`agents_need`]) down to
/// AGENTS_MIN_W, and hand the rest to the session pane; stacked, it takes
/// its cards' rows, the vertical padding, and at most half of the body.
fn agents_pane(app: &App, width: i32, h: i32) -> (i32, i32) {
    // Box insets top and bottom, plus the title row.
    const CHROME_H: i32 = 2 * BOX_PAD_Y as i32 + 1;
    if width < STACK_BELOW {
        fn sub_count(subs: &[crate::model::Sub], show: bool) -> i32 {
            subs.iter()
                .map(|s| {
                    let here = if show || matches!(s.state, State::Working | State::Waiting) {
                        1
                    } else {
                        0
                    };
                    here + sub_count(&s.subs, show)
                })
                .sum()
        }
        let extra: i32 = app
            .agents
            .iter()
            .map(|a| sub_count(&a.subs, app.show_inactive))
            .sum();
        // Legend rows past the bottom padding shrink the cards area, so
        // the stacked pane grows by them.
        let legend_extra = pane_legend_fit(app, width - 2 * BOX_PAD_X as i32)
            .map(|(_, _, h)| (h - BOX_PAD_Y as i32 + 1).max(0))
            .unwrap_or(0);
        let cards_h = CARD_H * app.agents.len() as i32 + extra + legend_extra + CHROME_H;
        return (width, cards_h.min(h / 2).max(CHROME_H + 1));
    }
    let cap = AGENTS_W.min(width * 2 / 5);
    (agents_need(app).clamp(AGENTS_MIN_W.min(cap), cap), h)
}

/// Draws the agents pane at (x, y), w x h: the `AGENTS [n]` title on its first
/// content row, then one card per agent, with a single borderless legend
/// (model initials, a divider, then the states) right-aligned at the
/// very bottom right. The pane is a box inset like a bordered pane
/// (BOX_PAD_X/BOX_PAD_Y) but draws no border and no box title.
/// When the cards overflow, the pane's right column is drawn as a rule
/// carrying the scrollbar; otherwise that column stays blank. Returns the
/// cards' avatar placements.
fn agent_pane(app: &App, frame: &mut Frame, x: i32, y: i32, w: i32, h: i32) -> Vec<Placement> {
    let area = rect(x, y, w, h).intersection(frame.area());
    if area.is_empty() {
        return Vec::new();
    }
    let inner = area.inner(Margin::new(BOX_PAD_X, BOX_PAD_Y));
    if inner.is_empty() {
        return Vec::new();
    }
    let title = Rect::new(inner.x, inner.y, inner.width, 1);
    draw_line(
        frame,
        title,
        Line::from(Span::styled(
            format!("AGENTS [{}]", app.agents.len()),
            app.styles.title(),
        )),
    );
    // The legend sits at the very bottom right, its last row one row
    // above the pane's last row — just above the conversation pane's
    // lower border beside it. Of the bottom padding rows only the one
    // the legend ends on is free; legend rows beyond it come out of
    // the cards area's bottom. A legend that would reach the title
    // row (short pane) is not drawn and reserves nothing.
    let legend = pane_legend_fit(app, inner.width as i32);
    let legend_top = legend
        .as_ref()
        .map(|(_, _, h)| area.y as i32 + area.height as i32 - *h - 1);
    let legend_fits = legend_top.is_some_and(|top| top > inner.y as i32);
    let legend_reserve = if legend_fits {
        (legend.as_ref().unwrap().2 - BOX_PAD_Y as i32 + 1).max(0)
    } else {
        0
    };
    let cards = Rect::new(
        inner.x,
        inner.y + 1,
        inner.width,
        inner.height.saturating_sub(1 + legend_reserve as u16),
    );
    let (imgs, start, visible) = agent_cards(app, frame, cards);
    if legend_fits {
        let (lines, legend_w, legend_h) = legend.unwrap();
        let legend_area = rect(
            inner.x as i32 + inner.width as i32 - legend_w,
            legend_top.unwrap(),
            legend_w,
            legend_h,
        );
        frame.render_widget(Paragraph::new(lines), legend_area);
    }
    if app.agents.len() > visible {
        let right = Rect::new(area.right() - 1, area.y, 1, area.height);
        frame.render_widget(
            Block::default()
                .borders(Borders::RIGHT)
                .border_style(pane_border(app, Focus::Agents)),
            right,
        );
    }
    vscroll(
        app,
        frame,
        area.right() as i32 - 1,
        cards.y as i32,
        cards.height as i32,
        Focus::Agents,
        app.agents.len(),
        visible,
        start,
    );
    imgs
}

/// One card per session inside the agents pane's inner area: state icon,
/// avatar and name, and cwd. No card is
/// bordered; the selected card's title is green. Agents sharing a
/// worktree parent directory (at least two, parent at least two levels
/// deep) are grouped under a header naming that parent, their cards
/// indented with tree-branch connectors. An agent in a running master
/// checkout is the root of the tree for its linked worktrees: its card
/// comes first, unindented, and those worktrees' cards follow indented
/// with connectors, with no parent header. Items are windowed whole so the
/// selected card stays visible. Returns the placements plus the card
/// window's start index and visible card count, for the scrollbar.
fn agent_cards(app: &App, frame: &mut Frame, area: Rect) -> (Vec<Placement>, usize, usize) {
    if area.is_empty() {
        return (Vec::new(), 0, 0);
    }
    if app.agents.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                clip("no sessions yet", area.width as i32),
                app.styles.dim(),
            ))),
            area,
        );
        return (Vec::new(), 0, 0);
    }
    #[derive(Clone)]
    enum Item {
        Header {
            path: String,
            count: usize,
        },
        Card {
            idx: usize,
            grouped: bool,
            last_in_group: bool,
            tree_root: bool,
        },
        /// One subagent row under its agent's card; `depth` indents it.
        /// `last` marks the last visible sibling, `ancestors_last[l]` the
        /// same for the ancestor at level `l` — together they draw the
        /// tree rule and branch stub like the worktree groups.
        Sub {
            agent: usize,
            name: String,
            state: State,
            model: String,
            depth: usize,
            last: bool,
            ancestors_last: Vec<bool>,
        },
    }
    impl Item {
        fn height(&self) -> i32 {
            match self {
                Item::Header { .. } | Item::Sub { .. } => 1,
                Item::Card { .. } => CARD_H,
            }
        }
    }
    /// Appends an agent's subagents (flattened) after its card, so windowed
    /// whole items below keep them under their card. `ancestors_last`
    /// tracks, per depth level, whether the ancestor sub there was the
    /// last of its visible siblings; a hidden sub still contributes its
    /// level (its children keep their indent), continuing the rule when
    /// a visible sibling follows it.
    fn push_subs(
        seq: &mut Vec<Item>,
        agent: usize,
        subs: &[crate::model::Sub],
        depth: usize,
        show_inactive: bool,
        ancestors_last: &mut Vec<bool>,
    ) {
        let visible_total = subs
            .iter()
            .filter(|s| visible_sub(s, show_inactive))
            .count();
        let mut seen_visible = 0usize;
        for (idx, s) in subs.iter().enumerate() {
            let vis = visible_sub(s, show_inactive);
            let last = if vis {
                seen_visible += 1;
                seen_visible == visible_total
            } else {
                !subs[idx + 1..]
                    .iter()
                    .any(|s| visible_sub(s, show_inactive))
            };
            if vis {
                seq.push(Item::Sub {
                    agent,
                    name: s.name.clone(),
                    state: s.state,
                    model: s.model.clone(),
                    depth,
                    last,
                    ancestors_last: ancestors_last.clone(),
                });
            }
            ancestors_last.push(last);
            push_subs(
                seq,
                agent,
                &s.subs,
                depth + 1,
                show_inactive,
                ancestors_last,
            );
            ancestors_last.pop();
        }
    }
    // Group by parent directory when at least two agents share a parent at
    // least two levels deep (e.g. /app/ai-playground/{david,jon,lili});
    // shallow parents (/app) stay ungrouped.
    let parent_of = |cwd: &str| -> Option<String> {
        let p = std::path::Path::new(cwd).parent()?;
        if p.components().count() >= 3 {
            Some(p.to_string_lossy().into_owned())
        } else {
            None
        }
    };
    // Worktrees whose master is running are placed under that master's card
    // below, so they are left out of the parent-directory groups.
    let masters: std::collections::HashSet<&str> = app
        .agents
        .iter()
        .filter(|ag| ag.is_master())
        .filter_map(|ag| ag.master())
        .collect();
    let under_master =
        |ag: &Agent| !ag.is_master() && ag.master().is_some_and(|m| masters.contains(m));
    let mut counts: std::collections::HashMap<String, usize> = Default::default();
    for ag in app.agents.iter().filter(|ag| !under_master(ag)) {
        if let Some(p) = parent_of(&ag.cwd) {
            *counts.entry(p).or_default() += 1;
        }
    }
    // Index of the last agent of each group, which gets the └ connector.
    let mut last_of: std::collections::HashMap<String, usize> = Default::default();
    for (idx, ag) in app.agents.iter().enumerate() {
        if under_master(ag) {
            continue;
        }
        if let Some(p) = parent_of(&ag.cwd).filter(|p| counts.get(p).copied().unwrap_or(0) >= 2) {
            last_of.insert(p, idx);
        }
    }
    let grouped_parent = |cwd: &str| -> Option<String> {
        let p = parent_of(cwd)?;
        (counts.get(&p).copied().unwrap_or(0) >= 2).then_some(p)
    };
    let mut seq: Vec<Item> = Vec::new();
    let mut seen: std::collections::HashSet<String> = Default::default();
    // Masters already carrying their worktrees below their card (several
    // agents can run in one master checkout; App stores agents in pane
    // order, so the first carries them and later ones must not repeat them).
    let mut carried: std::collections::HashSet<String> = Default::default();
    for (idx, ag) in app.agents.iter().enumerate() {
        if under_master(ag) {
            continue;
        }
        if ag.is_master() {
            let kids: Vec<usize> = if carried.insert(ag.master().unwrap_or_default().to_string()) {
                app.agents
                    .iter()
                    .enumerate()
                    .filter(|(_, o)| !o.is_master() && o.master() == ag.master())
                    .map(|(i, _)| i)
                    .collect()
            } else {
                Vec::new()
            };
            if !kids.is_empty() {
                seq.push(Item::Card {
                    idx,
                    grouped: false,
                    last_in_group: false,
                    tree_root: true,
                });
                push_subs(
                    &mut seq,
                    idx,
                    &ag.subs,
                    0,
                    app.show_inactive,
                    &mut Vec::new(),
                );
                for (k, &kid) in kids.iter().enumerate() {
                    seq.push(Item::Card {
                        idx: kid,
                        grouped: true,
                        last_in_group: k + 1 == kids.len(),
                        tree_root: false,
                    });
                    push_subs(
                        &mut seq,
                        kid,
                        &app.agents[kid].subs,
                        0,
                        app.show_inactive,
                        &mut Vec::new(),
                    );
                }
                continue;
            }
        }
        match grouped_parent(&ag.cwd) {
            Some(p) => {
                if seen.insert(p.clone()) {
                    seq.push(Item::Header {
                        count: counts[&p],
                        path: p.clone(),
                    });
                }
                seq.push(Item::Card {
                    idx,
                    grouped: true,
                    last_in_group: last_of[&p] == idx,
                    tree_root: false,
                });
                push_subs(
                    &mut seq,
                    idx,
                    &ag.subs,
                    0,
                    app.show_inactive,
                    &mut Vec::new(),
                );
            }
            None => {
                seq.push(Item::Card {
                    idx,
                    grouped: false,
                    last_in_group: false,
                    tree_root: false,
                });
                push_subs(
                    &mut seq,
                    idx,
                    &ag.subs,
                    0,
                    app.show_inactive,
                    &mut Vec::new(),
                );
            }
        }
    }
    let sel_item = seq
        .iter()
        .position(|it| match it {
            Item::Card { idx, .. } => *idx == app.sel && app.sub_sel.is_none(),
            Item::Sub { agent, name, .. } => {
                *agent == app.sel
                    && app
                        .sub_sel
                        .as_deref()
                        .is_some_and(|p| p.ends_with(&format!("/{}.jsonl", name)))
            }
            Item::Header { .. } => false,
        })
        .unwrap_or_else(|| {
            seq.iter()
                .position(|it| matches!(it, Item::Card { idx, .. } if *idx == app.sel))
                .unwrap_or(0)
        });
    // Window whole items upward from the selection so it stays visible.
    let view_h = area.height as i32;
    let mut start_idx = sel_item;
    let mut fit_h = seq[sel_item.min(seq.len().saturating_sub(1))].height();
    for idx in (0..sel_item).rev() {
        let ih = seq[idx].height();
        if fit_h + ih > view_h {
            break;
        }
        fit_h += ih;
        start_idx = idx;
    }
    let cards_before = seq[..start_idx]
        .iter()
        .filter(|it| matches!(it, Item::Card { .. }))
        .count();
    let mut imgs = Vec::new();
    let mut visible_cards = 0usize;
    // A group rule still running across sub rows of the previous card.
    let mut rule_pending = false;
    let mut y = area.y as i32;
    for item in &seq[start_idx..] {
        let ih = item.height();
        if y + ih > area.y as i32 + area.height as i32 {
            break;
        }
        match item {
            Item::Header { path, count } => {
                let base = std::path::Path::new(path)
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| path.clone());
                let line = Line::from(vec![
                    Span::styled(clip(&base, area.width as i32), app.styles.bold()),
                    Span::styled(
                        clip(&format!(" {path} ({count})"), area.width as i32),
                        app.styles.dim(),
                    ),
                ]);
                draw_line(frame, rect(area.x as i32, y, area.width as i32, 1), line);
            }
            Item::Sub {
                agent,
                name,
                state,
                model,
                depth,
                last,
                ancestors_last,
            } => {
                let _ = agent;
                // Sub rows hang past the parent avatar's right edge, clear
                // of the worktree rule; the state icon sits in the pane's
                // left column (aligned with the cards), the mini avatar
                // (2x1) further right, then the name, then the model
                // right after it. Blue marks subagents.
                let model = model_initials(model);
                let selected_sub = app
                    .sub_sel
                    .as_deref()
                    .is_some_and(|p| p.ends_with(&format!("/{}.jsonl", name)));
                let style = if selected_sub {
                    app.styles.selected_title()
                } else if *state == State::Done {
                    app.styles.dim()
                } else {
                    app.styles.fg(12)
                };
                // Every status icon shares the pane's left column, cards
                // and subs alike; the mini avatar keeps its offset.
                let status_x = area.x as i32;
                let x0 = area.x as i32 + AVATAR_COLS as i32 + 3 + 2 * (*depth as i32);
                let text_x = x0 + MINI_AVATAR_COLS as i32 + 1;
                let avail = (area.x as i32 + area.width as i32 - text_x).max(0);
                let model_reserve = if model.is_empty() {
                    0
                } else {
                    2 + display_width(&model) as i32
                };
                let depth_pad = 2 * (*depth as i32);
                let right_w = if avail >= depth_pad + display_width(name) as i32 + model_reserve {
                    model_reserve
                } else {
                    model_reserve.min(avail / 2)
                };
                let name_w = (avail - right_w - depth_pad).max(0);
                let name_text = clip(name, name_w);
                // No padding before the model: it sits right after the
                // name. Padding only stretches a model-less row.
                let name_gap = if model.is_empty() {
                    (name_w - display_width(&name_text) as i32).max(0)
                } else {
                    0
                };
                let mut spans = vec![Span::styled(
                    format!(
                        "{}{}{}",
                        "  ".repeat(*depth),
                        name_text,
                        " ".repeat(name_gap as usize)
                    ),
                    style,
                )];
                if !model.is_empty() {
                    spans.push(Span::styled(format!("  {model}"), app.styles.dim()));
                }
                draw_line(frame, rect(text_x, y, avail, 1), Line::from(spans));
                if let Some(cell) = frame.buffer_mut().cell_mut((status_x as u16, y as u16)) {
                    cell.set_symbol(status_icon(*state, app.spin));
                    cell.set_style(status_style(app, *state));
                }
                let slot = Slot {
                    name: name.clone(),
                    x: 0,
                    y: 0,
                    cols: MINI_AVATAR_COLS,
                    rows: MINI_AVATAR_ROWS,
                };
                imgs.extend(avatar::place_in(
                    &[slot],
                    x0,
                    y,
                    MINI_AVATAR_COLS as i32,
                    1,
                    &app.pics,
                ));
                // Keep a pending group rule running through the sub rows.
                if rule_pending {
                    if let Some(cell) = frame.buffer_mut().cell_mut((area.x + 2, y as u16)) {
                        cell.set_symbol("┃");
                        cell.set_style(app.styles.dim());
                    }
                }
                // Subagent tree, like the worktree groups: a vertical rule
                // per depth level at area.x+5+2*lvl (the mini avatar sits
                // at +7+2*depth, just right of this row's stub), continuing
                // while the ancestor at that level has siblings below.
                let rule_at = |lvl: i32| area.x + 5 + 2 * lvl as u16;
                for (lvl, anc_last) in ancestors_last.iter().enumerate() {
                    if !anc_last {
                        if let Some(cell) =
                            frame.buffer_mut().cell_mut((rule_at(lvl as i32), y as u16))
                        {
                            cell.set_symbol("┃");
                            cell.set_style(app.styles.dim());
                        }
                    }
                }
                let own_x = rule_at(*depth as i32);
                for (x, sym) in [(own_x, if *last { "┗" } else { "┣" }), (own_x + 1, "━")] {
                    if let Some(cell) = frame.buffer_mut().cell_mut((x, y as u16)) {
                        cell.set_symbol(sym);
                        cell.set_style(app.styles.dim());
                    }
                }
            }
            Item::Card {
                idx,
                grouped,
                last_in_group,
                tree_root,
            } => {
                visible_cards += 1;
                let ag = &app.agents[*idx];
                let selected = *idx == app.sel;
                // Children sit 4 columns in: the tree rule is at +2 (under the
                // root avatar's centre), its ┣━ stub at +2..+3, then a gap.
                let indent = if *grouped { 4 } else { 0 };
                let card = rect(
                    area.x as i32 + indent,
                    y,
                    area.width as i32 - indent,
                    CARD_H,
                );
                if card.width > 0 {
                    let w = card.width as i32;
                    // Space for the status icon column, avatar, gap,
                    // vendor icon, gap: the name starts after all of them
                    // (the icon picture sits in its 2 cells); the icon
                    // itself is drawn in the pane's left column below.
                    let pad = " ".repeat((STATUS_COL_W + AVATAR_COLS + ICON_COLS + 2) as usize);
                    // The model follows the name after two spaces; on a
                    // pane narrower than the content, name and model split
                    // the remaining width and clip.
                    let model_text = model_initials(&ag.model);
                    let model_reserve = if model_text.is_empty() {
                        0
                    } else {
                        2 + display_width(&model_text) as i32
                    };
                    let remaining = (w - pad.len() as i32).max(0);
                    let right_w = if remaining >= display_width(&ag.name) as i32 + model_reserve {
                        model_reserve
                    } else {
                        model_reserve.min(remaining / 2)
                    };
                    let avail = (remaining - right_w).max(0);
                    let name_text = clip(&ag.name, avail);
                    // No padding before the model: it follows the name
                    // after two spaces at any pane width. Padding only
                    // stretches a model-less row.
                    let gap = if model_text.is_empty() {
                        (avail - display_width(&name_text) as i32).max(0)
                    } else {
                        0
                    };
                    let title_style = if selected {
                        app.styles.selected_title()
                    } else {
                        app.styles.bold()
                    };
                    let mut name_spans = vec![Span::styled(
                        format!("{pad}{name_text}{}", " ".repeat(gap as usize)),
                        title_style,
                    )];
                    if !model_text.is_empty() {
                        name_spans.push(Span::styled(format!("  {model_text}"), app.styles.dim()));
                    }
                    let name_line = Line::from(name_spans);
                    let dir_line = Line::from(Span::styled(
                        clip(&format!("{pad}{}", ag.cwd), w),
                        app.styles.dim(),
                    ));
                    let rows = vec![name_line, dir_line];
                    frame.render_widget(Paragraph::new(rows), card);
                    // The status icon goes in the pane's left column,
                    // aligned across grouped, ungrouped and sub rows.
                    if let Some(cell) = frame.buffer_mut().cell_mut((area.x, y as u16)) {
                        cell.set_symbol(status_icon(ag.state, app.spin));
                        cell.set_style(status_style(app, ag.state));
                    }
                    let slot = Slot {
                        name: ag.dir().to_string(),
                        x: 0,
                        y: 0,
                        cols: AVATAR_COLS,
                        rows: AVATAR_ROWS,
                    };
                    imgs.extend(avatar::place_in(
                        &[slot],
                        card.x as i32 + STATUS_COL_W,
                        card.y as i32,
                        card.width as i32,
                        card.height as i32,
                        &app.pics,
                    ));
                    // Vendor icon before the name, on the name row.
                    let icon_slot = Slot {
                        name: icon::name(ag.kind),
                        x: STATUS_COL_W + AVATAR_COLS + 1,
                        y: 0,
                        cols: ICON_COLS,
                        rows: ICON_ROWS,
                    };
                    imgs.extend(avatar::place_in(
                        &[icon_slot],
                        card.x as i32,
                        card.y as i32,
                        card.width as i32,
                        card.height as i32,
                        &app.pics,
                    ));
                }
                if *grouped || *tree_root {
                    // Heavy tree rule at the root avatar's centre column, drawn
                    // after the card text. The root's rule starts on its avatar's
                    // top row, under the picture, and runs down through its group.
                    // A child's ┣━ (┗━ for the group's last card) sits on its name
                    // row, the card's top row; the last child's rule ends there —
                    // or, when the last card has subagents, at its last sub row,
                    // which is drawn below via `rule_pending`.
                    let first = card.y as i32;
                    let ends_here = *last_in_group
                        && !has_visible_subs(&app.agents[*idx].subs, app.show_inactive);
                    let last = if ends_here {
                        card.y as i32
                    } else {
                        card.y as i32 + CARD_H - 1
                    };
                    rule_pending = !ends_here;
                    match (*grouped, *last_in_group) {
                        (true, true) if !ends_here => {
                            // Last card with subs: rule runs to the card bottom.
                            for row in first..=last {
                                if let Some(cell) =
                                    frame.buffer_mut().cell_mut((area.x + 2, row as u16))
                                {
                                    cell.set_symbol("┃");
                                    cell.set_style(app.styles.dim());
                                }
                            }
                            if let Some(cell) =
                                frame.buffer_mut().cell_mut((area.x + 2, card.y as u16))
                            {
                                cell.set_symbol("┣");
                                cell.set_style(app.styles.dim());
                            }
                            if let Some(cell) =
                                frame.buffer_mut().cell_mut((area.x + 3, card.y as u16))
                            {
                                cell.set_symbol("━");
                                cell.set_style(app.styles.dim());
                            }
                        }
                        _ => {
                            for row in first..=last {
                                let name_row = *grouped && row == card.y as i32;
                                let sym = if name_row {
                                    if *last_in_group {
                                        "┗"
                                    } else {
                                        "┣"
                                    }
                                } else {
                                    "┃"
                                };
                                if let Some(cell) =
                                    frame.buffer_mut().cell_mut((area.x + 2, row as u16))
                                {
                                    cell.set_symbol(sym);
                                    cell.set_style(app.styles.dim());
                                }
                                if name_row {
                                    if let Some(cell) =
                                        frame.buffer_mut().cell_mut((area.x + 3, row as u16))
                                    {
                                        cell.set_symbol("━");
                                        cell.set_style(app.styles.dim());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        y += ih;
    }
    (imgs, cards_before, visible_cards)
}

/// Whether any subagent in the subtree has a visible row.
fn has_visible_subs(subs: &[crate::model::Sub], show: bool) -> bool {
    subs.iter()
        .any(|s| visible_sub(s, show) || has_visible_subs(&s.subs, show))
}

/// Initials label for a model name: the provider prefix (before the
/// last `/`) is dropped, each word chunk contributes its first letter
/// uppercased, and any version chunks follow after a `-`, joined with
/// `.` (`opencode-go/muse-ember-1.1` → `ME-1.1`, `claude-haiku-5-5` →
/// `CH-5.5`). A chunk mixing letters and a version (`qwen3.7`) gives
/// its letter plus the embedded version; a chunk starting with a
/// digit is a version chunk whole (`70b`). Empty when the agent has
/// no model yet.
fn model_initials(model: &str) -> String {
    if model.is_empty() {
        return String::new();
    }
    let base = model.rsplit('/').next().unwrap_or(model);
    let mut initials = String::new();
    let mut version: Vec<&str> = Vec::new();
    for part in base.split('-').filter(|p| !p.is_empty()) {
        let alpha_len = part
            .find(|c: char| !c.is_alphabetic())
            .unwrap_or(part.len());
        let (alpha, rest) = part.split_at(alpha_len);
        if alpha.is_empty() {
            let v = part.trim_matches('.');
            if part.starts_with(|c: char| c.is_ascii_digit()) && !v.is_empty() {
                version.push(v);
            }
            continue;
        }
        if let Some(c) = alpha.chars().next() {
            initials.extend(c.to_uppercase());
        }
        if !rest.is_empty() {
            let vlen = rest
                .find(|c: char| !(c.is_ascii_digit() || c == '.'))
                .unwrap_or(rest.len());
            let v = rest[..vlen].trim_matches('.');
            if !v.is_empty() {
                version.push(v);
            }
        }
    }
    if initials.is_empty() {
        return version.join(".");
    }
    if version.is_empty() {
        initials
    } else {
        format!("{initials}-{}", version.join("."))
    }
}

/// Whether a subagent's row shows: always for working/waiting, for
/// done/idle only when `show_inactive` is on. Children of a hidden row
/// still show at their own depth when active.
fn visible_sub(s: &crate::model::Sub, show: bool) -> bool {
    show || matches!(s.state, State::Working | State::Waiting)
}

/// Column width of the timeline lane labels (worktree dir names).
const TL_GUTTER: i32 = 14;
/// Most lanes the timeline shows at once; the rest window around the
/// selection like the agent cards.
const TL_MAX_LANES: i32 = 12;
/// Timeline padding inside its box, columns on each side. Wider than the
/// bordered panes' so the lanes stay clear of the neighbouring pane.
const TL_PAD_X: u16 = 4;
/// Timeline padding inside its box, rows at the top and bottom.
const TL_PAD_Y: u16 = 2;

/// The agents the timeline shows, with their indices: those with at least
/// one record.
fn timeline_agents(app: &App) -> impl Iterator<Item = (usize, &Agent)> {
    app.agents
        .iter()
        .enumerate()
        .filter(|(_, ag)| !ag.session.records.is_empty())
}

/// Height of the timeline pane: two rows per lane (pill plus model name
/// underneath), the axis, a spacer and the legend, and the padding rows
/// above and below, up to three fifths of the screen.
fn timeline_height(app: &App, frame_h: i32) -> i32 {
    let lanes = timeline_agents(app).count() as i32;
    let want = lanes.min(TL_MAX_LANES) * 2 + 3 + 2 * TL_PAD_Y as i32;
    want.min((frame_h * 3 / 5).max(3))
}

fn stamp_hm(t: SystemTime) -> String {
    use chrono::DateTime;
    let dt: DateTime<Local> = t.into();
    dt.format("%H:%M").to_string()
}

fn rec_time(r: &Record) -> Option<SystemTime> {
    r.time
        .as_ref()
        .map(|t| SystemTime::UNIX_EPOCH + Duration::from_millis(t.timestamp_millis().max(0) as u64))
}

/// The timeline's overall range: from the earliest session start to now
/// (or the latest activity, whichever is later), padded to a minute.
fn tl_range(app: &App) -> Option<(SystemTime, SystemTime)> {
    let mut t0: Option<SystemTime> = None;
    let mut t1: Option<SystemTime> = None;
    let mut eat = |t: SystemTime| {
        t0 = Some(t0.map_or(t, |v| v.min(t)));
        t1 = Some(t1.map_or(t, |v| v.max(t)));
    };
    for (_, ag) in timeline_agents(app) {
        if let Some(s) = ag.session.started {
            eat(s.into());
        }
        if let Some(m) = ag.session.modified {
            eat(m);
        }
        for r in ag.session.records.iter() {
            if let Some(t) = rec_time(r) {
                eat(t);
            }
        }
    }
    let (t0, t1) = (t0?, t1?);
    let now = SystemTime::now();
    let t1 = t1.max(now);
    let t1 = if t1
        .duration_since(t0)
        .is_ok_and(|d| d < Duration::from_secs(60))
    {
        t0 + Duration::from_secs(60)
    } else {
        t1
    };
    Some((t0, t1))
}

/// Maps `t` onto a plot `w` cells wide spanning `[t0, t1]`; clamped inside.
pub(super) fn tl_pos(t: SystemTime, t0: SystemTime, t1: SystemTime, w: i32) -> i32 {
    if w <= 1 || t1 <= t0 {
        return 0;
    }
    let span = t1.duration_since(t0).unwrap_or_default().as_millis() as i128;
    let rel = t
        .duration_since(t0)
        .map(|d| d.as_millis() as i128)
        .unwrap_or(0);
    ((rel * (w as i128 - 1)) / span).clamp(0, w as i128 - 1) as i32
}

/// The agent's first known time: session start, else its first record,
/// else the transcript's last write.
fn agent_start(ag: &Agent) -> Option<SystemTime> {
    ag.session
        .started
        .map(SystemTime::from)
        .or_else(|| ag.session.records.first().and_then(rec_time))
        .or(ag.session.modified)
}

/// The agent's last known activity: transcript mtime, else its newest
/// record time, else its start.
fn agent_last(ag: &Agent) -> Option<SystemTime> {
    ag.session
        .modified
        .or_else(|| ag.session.records.last().and_then(rec_time))
        .or_else(|| agent_start(ag))
}

/// Per-model usage shares across all agents: a name, a proportional bar,
/// its percentage of the total, and the total itself (tokens, or
/// assistant messages when no usage was recorded). Sorted descending.
fn model_usage(app: &App) -> (Vec<(String, u64)>, bool) {
    let mut tokens: std::collections::BTreeMap<String, u64> = Default::default();
    let mut msgs: std::collections::BTreeMap<String, u64> = Default::default();
    for ag in &app.agents {
        for (m, v) in &ag.session.model_tokens {
            *tokens.entry(m.clone()).or_default() += *v;
        }
        for (m, v) in &ag.session.model_msgs {
            *msgs.entry(m.clone()).or_default() += *v;
        }
    }
    let (map, by_tokens) = if tokens.values().sum::<u64>() > 0 {
        (tokens, true)
    } else {
        (msgs, false)
    };
    let mut rows: Vec<(String, u64)> = map.into_iter().collect();
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    (rows, by_tokens)
}

fn fmt_num(v: u64) -> String {
    if v >= 1_000_000 {
        format!("{:.1}M", v as f64 / 1_000_000.0)
    } else if v >= 1_000 {
        format!("{:.1}k", v as f64 / 1_000.0)
    } else {
        format!("{v}")
    }
}

/// Draws the STATS pane at (x, y), w x h: each model's percentage share of
/// overall usage across the running sessions.
fn stats_pane(app: &App, frame: &mut Frame, x: i32, y: i32, w: i32, h: i32) {
    let area = rect(x, y, w, h).intersection(frame.area());
    if area.is_empty() {
        return;
    }
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(app.styles.border())
        .title(Span::styled(" STATS ", app.styles.title()));
    let inner = block.inner(area).inner(Margin::new(PANE_PAD_X, PANE_PAD_Y));
    frame.render_widget(block, area);
    if inner.is_empty() {
        return;
    }
    let iw = inner.width as i32;
    let (rows, by_tokens) = model_usage(app);
    let total: u64 = rows.iter().map(|(_, v)| *v).sum();
    let mut lines: Vec<Line<'static>> = Vec::new();
    if rows.is_empty() || total == 0 {
        lines.push(Line::from(Span::styled("no usage yet", app.styles.dim())));
    } else {
        let unit = if by_tokens { "tokens" } else { "msgs" };
        lines.push(Line::from(Span::styled(
            clip(&format!("total {} {unit}", fmt_num(total)), iw),
            app.styles.dim(),
        )));
        // The label field is sized by the widest suffix (` 75% 300`), so
        // every bar aligns and the label gets all remaining columns: at
        // narrow widths the full name clips after the initials.
        let items: Vec<(String, String, String, String)> = rows
            .iter()
            .map(|(model, v)| {
                let pct = (v * 100 / total) as u32;
                let bar_n = ((pct as usize) * 5 / 100).max(1).min(5);
                let bar: String = "█".repeat(bar_n) + &"░".repeat(5 - bar_n);
                let initials = model_initials(model);
                let label = if initials.is_empty() {
                    model.clone()
                } else {
                    format!("{initials} {model}")
                };
                (
                    model.clone(),
                    label,
                    bar,
                    format!(" {pct}% {}", fmt_num(*v)),
                )
            })
            .collect();
        let suffix_w = items
            .iter()
            .map(|(_, _, _, s)| display_width(s) as i32)
            .max()
            .unwrap_or(0);
        let label_w = (iw - 5 - suffix_w).max(4);
        for (model, label, bar, suffix) in &items {
            let name = clip(label, label_w);
            lines.push(Line::from(vec![
                Span::styled(
                    format!("{name:<width$}", width = label_w as usize),
                    app.styles.fg(sender_colour(model)),
                ),
                Span::styled(bar.clone(), app.styles.fg(sender_colour(model))),
                Span::raw(suffix.clone()),
            ]));
        }
    }
    frame.render_widget(Paragraph::new(lines), inner);
}

/// Draws the borderless timeline at (x, y), w x h: a time axis and one
/// pill lane per agent. The TIMELINE label sits in the axis gutter.
/// Returns the vendor-icon placements before the lane labels.
fn timeline_pane(app: &App, frame: &mut Frame, x: i32, y: i32, w: i32, h: i32) -> Vec<Placement> {
    let area = rect(x, y, w, h).intersection(frame.area());
    if area.is_empty() {
        return Vec::new();
    }
    let inner = area.inner(Margin::new(TL_PAD_X, TL_PAD_Y));
    let plot_w = (inner.width as i32 - TL_GUTTER).max(0);
    let range = tl_range(app);
    let mut rows: Vec<Line<'static>> = Vec::new();
    // Axis row: a tick line with clock labels overlaid at the plot ends
    // (and the middle when the pane is wide enough), all in dim style.
    let mut axis_chars = vec!['─'; plot_w.max(0) as usize];
    if plot_w > 2 {
        for q in [1i32, 2, 3] {
            axis_chars[(plot_w * q / 4) as usize] = '┬';
        }
    }
    if let Some((t0, t1)) = range {
        let put = |chars: &mut Vec<char>, at: i32, text: &str| {
            for (i, ch) in text.chars().enumerate() {
                let idx = at + i as i32;
                if idx >= 0 && (idx as usize) < chars.len() {
                    chars[idx as usize] = ch;
                }
            }
        };
        put(&mut axis_chars, 0, &stamp_hm(t0));
        put(&mut axis_chars, plot_w - 5, &stamp_hm(t1));
        if plot_w >= 40 {
            let mid = t0 + t1.duration_since(t0).unwrap_or_default() / 2;
            put(&mut axis_chars, plot_w / 2 - 2, &stamp_hm(mid));
        }
    }
    let axis_text: String = axis_chars.into_iter().collect();
    let gutter_style = if app.focus == Focus::Timeline {
        pane_border(app, Focus::Timeline)
    } else {
        app.styles.dim()
    };
    rows.push(Line::from(vec![
        Span::styled(
            format!("{:<width$}", "TIMELINE", width = TL_GUTTER as usize),
            gutter_style,
        ),
        Span::styled(axis_text, app.styles.dim()),
    ]));
    // A spacer row sits under the axis, as lanes are spaced under the pill.
    rows.push(Line::default());
    // Rows left under the spacer: each lane is two rows (pill, model name),
    // and the last row is the legend.
    let lane_room = ((inner.height as i32 - 3).max(0) / 2) as usize;
    let (lanes, lane_start, lane_visible, lane_kinds) =
        timeline_lanes(app, plot_w, range, lane_room);
    for line in lanes {
        rows.push(line);
    }
    rows.push(Line::from(Span::styled(
        clip(
            "● user  ◆ assistant  ▲ toolResult  % = active share",
            inner.width as i32,
        ),
        app.styles.dim(),
    )));
    frame.render_widget(Paragraph::new(rows), inner);
    // Vendor icons before the lane labels: lane k's pill row is under the
    // axis row and spacer, two rows per lane.
    let slots: Vec<Slot> = lane_kinds
        .iter()
        .enumerate()
        .map(|(k, kind)| Slot {
            name: icon::name(*kind),
            x: 0,
            y: 2 + 2 * k as i32,
            cols: ICON_COLS,
            rows: ICON_ROWS,
        })
        .collect();
    let placements = avatar::place_in(
        &slots,
        inner.x as i32,
        inner.y as i32,
        inner.width as i32,
        inner.height as i32,
        &app.pics,
    );
    vscroll(
        app,
        frame,
        area.x as i32 + area.width as i32 - 1,
        area.y as i32,
        area.height as i32,
        Focus::Timeline,
        timeline_agents(app).count(),
        lane_visible,
        lane_start,
    );
    placements
}

/// One thin pill per visible agent, windowed around the selection: the
/// pill spans start..last-activity only, solid-filled in the agent's
/// colour, capped with semicircles, carrying the record markers and a
/// white percentage badge (active time as a share of start..now). After
/// the pill only the faint track continues to now, so unused time is
/// never coloured. The LLM model name sits on the row underneath,
/// aligned with the pill's start.
fn timeline_lanes(
    app: &App,
    plot_w: i32,
    range: Option<(SystemTime, SystemTime)>,
    lane_room: usize,
) -> (Vec<Line<'static>>, usize, usize, Vec<crate::source::Kind>) {
    let shown: Vec<(usize, &Agent)> = timeline_agents(app).collect();
    let visible = (TL_MAX_LANES as usize).min(shown.len()).min(lane_room);
    if shown.is_empty() || plot_w <= 0 {
        return (
            vec![Line::from(Span::styled(
                "no sessions yet",
                app.styles.dim(),
            ))],
            0,
            0,
            Vec::new(),
        );
    }
    // Window around the selection; an unshown selection keeps the top.
    let sel_pos = shown.iter().position(|(i, _)| *i == app.sel).unwrap_or(0);
    let start = if sel_pos >= visible && visible > 0 {
        sel_pos - visible + 1
    } else {
        0
    };
    let end = (start + visible).min(shown.len());
    let mut rows = Vec::new();
    let mut lane_kinds = Vec::new();
    for &(i, ag) in &shown[start..end] {
        lane_kinds.push(ag.kind);
        let dir = ag.dir();
        // Gutter layout: vendor icon (2 cells) + gap, then the dir label.
        let label_w = TL_GUTTER - ICON_COLS - 1;
        let label = clip(dir, label_w - 1);
        let label = format!(
            "{}{label:<width$}",
            " ".repeat((ICON_COLS + 1) as usize),
            width = label_w as usize
        );
        let label_style = if i == app.sel {
            app.styles.bold()
        } else {
            app.styles.fg(sender_colour(dir))
        };
        let Some((t0, t1)) = range else {
            rows.push(Line::from(vec![
                Span::styled(label.clone(), label_style),
                Span::styled("— no times", app.styles.dim()),
            ]));
            continue;
        };
        let (Some(start_t), Some(last_t)) = (agent_start(ag), agent_last(ag)) else {
            rows.push(Line::from(vec![
                Span::styled(label.clone(), label_style),
                Span::styled("— no times", app.styles.dim()),
            ]));
            continue;
        };
        let xa = tl_pos(start_t, t0, t1, plot_w);
        let xb = tl_pos(last_t, t0, t1, plot_w).max(xa);
        // The pill covers only the used time (start..last activity),
        // solid-filled in the agent's colour (hashed from its dir name),
        // on a faint track that runs the full plot width.
        let fill_c = sender_colour(dir);
        let fill = app.styles.fill(fill_c);
        let track = app.styles.dim();
        let mut cells: Vec<(char, Style)> = vec![('─', track); plot_w as usize];
        if plot_w > 2 {
            for q in [1i32, 2, 3] {
                cells[(plot_w * q / 4) as usize] = ('┆', track);
            }
        }
        for cx in xa..=xb {
            cells[cx as usize] = (' ', fill);
        }
        // Semicircle caps in the fill colour; the right cap ends the pill
        // at the last activity — nothing coloured beyond it.
        cells[xa as usize] = ('◖', app.styles.fg(fill_c));
        if xb > xa {
            cells[xb as usize] = ('◗', app.styles.fg(fill_c));
        }
        // Record markers on the filled part.
        for r in ag.session.records.iter() {
            let Some(rt) = rec_time(r) else { continue };
            let p = tl_pos(rt, t0, t1, plot_w);
            if p > xa && p < xb {
                let (glyph, style) = match r.role.as_str() {
                    "user" => ('●', app.styles.fg(7)),
                    "assistant" => ('◆', app.styles.fg(2)),
                    "toolResult" => ('▲', app.styles.fg(6)),
                    _ => ('■', track),
                };
                cells[p as usize] = (glyph, style.patch(fill));
            }
        }
        // White percentage badge inside the pill's right end: active time
        // as a share of start..now, in time.
        let pct = if t1 > start_t {
            let total = t1.duration_since(start_t).unwrap_or_default().as_secs() as f64;
            let done = last_t.duration_since(start_t).unwrap_or_default().as_secs() as f64;
            (done * 100.0 / total).clamp(0.0, 100.0) as u32
        } else {
            0
        };
        if xb - xa >= 7 {
            let badge = format!(" {pct}% ");
            let badge: String = badge.chars().take(5).collect();
            let bw = badge.chars().count() as i32;
            let b0 = (xb - bw).max(xa + 1);
            for (i, ch) in badge.chars().enumerate() {
                cells[(b0 + i as i32) as usize] = (ch, app.styles.fill_text(15));
            }
        }
        rows.push(cells_to_line(label.clone(), label_style, cells));
        // Underneath: the model name, aligned with the pill's start, over
        // faint gridlines at the axis quarters.
        let model = if ag.model.is_empty() {
            "—".to_string()
        } else {
            ag.model.clone()
        };
        let mut under: Vec<(char, Style)> = vec![(' ', Style::default()); plot_w as usize];
        if plot_w > 2 {
            for q in [1i32, 2, 3] {
                under[(plot_w * q / 4) as usize] = ('┆', track);
            }
        }
        let room = (plot_w - xa).max(0);
        for (i, ch) in clip(&model, room).chars().enumerate() {
            under[(xa as usize) + i] = (ch, app.styles.bold());
        }
        rows.push(cells_to_line(
            " ".repeat(TL_GUTTER as usize),
            label_style,
            under,
        ));
    }
    (rows, start, visible, lane_kinds)
}

/// Groups styled cells into spans behind a label span.
fn cells_to_line(label: String, label_style: Style, cells: Vec<(char, Style)>) -> Line<'static> {
    let mut spans = vec![Span::styled(label, label_style)];
    let mut cur = String::new();
    let mut cur_style: Option<Style> = None;
    for (ch, style) in cells {
        if cur_style == Some(style) {
            cur.push(ch);
        } else {
            if let Some(s) = cur_style {
                spans.push(Span::styled(std::mem::take(&mut cur), s));
            }
            cur.push(ch);
            cur_style = Some(style);
        }
    }
    if let Some(s) = cur_style {
        spans.push(Span::styled(cur, s));
    }
    Line::from(spans)
}

/// The session's state as a one-cell icon: a braille spinner while
/// working (frame picked by `tick`), filled circle when waiting, hollow
/// circle when idle, check when done. Plain glyphs, present in common
/// terminal fonts.
fn status_icon(s: State, tick: usize) -> &'static str {
    match s {
        State::Working => SPINNER[tick % SPINNER.len()],
        State::Waiting => "●",
        State::Idle => "○",
        State::Done => "✓",
    }
}

/// The agents pane's single legend, top to bottom: the model-initials
/// lines, a divider, then one vertical line per state at the bottom
/// (coloured icon, dim label, the working one following the spinner).
/// Every line is padded to the widest line so the text right-aligns.
/// With no models there is no model section and no divider. Returns
/// the lines and the widest plain line width.
fn pane_legend(app: &App, avail_w: i32) -> (Vec<Line<'static>>, i32) {
    let dim = app.styles.dim();
    let states = [
        (State::Working, "working"),
        (State::Waiting, "waiting"),
        (State::Idle, "idle"),
        (State::Done, "done"),
    ];
    let mut content_w: i32 = 0;
    for (state, label) in states {
        let glyph = status_icon(state, app.spin);
        content_w = content_w.max(display_width(&format!("{glyph} {label}")) as i32);
    }
    let model_lines = model_legend_lines(app, avail_w);
    for line in &model_lines {
        content_w = content_w.max(display_width(line) as i32);
    }
    // Every line is padded on the left to the widest line: the text is
    // right-aligned, flush at the right edge.
    let mut lines: Vec<Line<'static>> = Vec::new();
    if !model_lines.is_empty() {
        for l in &model_lines {
            let pad = content_w - display_width(l) as i32;
            lines.push(Line::from(vec![
                Span::raw(" ".repeat(pad.max(0) as usize)),
                Span::styled(l.clone(), dim),
            ]));
        }
        lines.push(Line::from(Span::styled(
            "─".repeat(content_w as usize),
            dim,
        )));
    }
    for (state, label) in states {
        let glyph = status_icon(state, app.spin);
        let pad = content_w - display_width(&format!("{glyph} {label}")) as i32;
        lines.push(Line::from(vec![
            Span::raw(" ".repeat(pad.max(0) as usize)),
            Span::styled(format!("{glyph} "), status_style(app, state)),
            Span::styled(label, dim),
        ]));
    }
    (lines, content_w)
}

/// The legend for an agents pane `inner_w` columns wide, as
/// `(lines, width, height)`. `None` when even the status lines do not
/// fit the width.
fn pane_legend_fit(app: &App, inner_w: i32) -> Option<(Vec<Line<'static>>, i32, i32)> {
    if inner_w <= 0 {
        return None;
    }
    let (lines, content_w) = pane_legend(app, inner_w);
    let h = lines.len() as i32;
    (content_w <= inner_w).then_some((lines, content_w, h))
}

/// The agents pane's model legend lines: one `ME-1.1 = muse-ember-1.1`
/// entry per distinct model among the agents and their subagents
/// (first-seen order, provider prefix dropped from the full name),
/// wrapped at `width` columns and capped at three rows, with a
/// `+n more` entry when more models than fit remain.
fn model_legend_lines(app: &App, width: i32) -> Vec<String> {
    const MAX_ROWS: usize = 3;
    fn collect(model: &str, seen: &mut Vec<(String, String)>) {
        if model.is_empty() {
            return;
        }
        let base = model.rsplit('/').next().unwrap_or(model);
        let initials = model_initials(model);
        if initials.is_empty() || base.is_empty() {
            return;
        }
        let key = (initials, base.to_string());
        if !seen.contains(&key) {
            seen.push(key);
        }
    }
    fn walk(subs: &[crate::model::Sub], seen: &mut Vec<(String, String)>) {
        for s in subs {
            collect(&s.model, seen);
            walk(&s.subs, seen);
        }
    }
    fn wrap(entries: &[String], width: i32) -> Vec<String> {
        let mut lines: Vec<String> = Vec::new();
        let mut cur = String::new();
        for e in entries {
            let cand = if cur.is_empty() {
                e.clone()
            } else {
                format!("{cur} · {e}")
            };
            if display_width(&cand) as i32 <= width {
                cur = cand;
            } else {
                if !cur.is_empty() {
                    lines.push(std::mem::take(&mut cur));
                }
                cur = clip(e, width);
            }
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
        lines
    }
    if width <= 0 {
        return Vec::new();
    }
    let mut seen: Vec<(String, String)> = Vec::new();
    for ag in &app.agents {
        collect(&ag.model, &mut seen);
        walk(&ag.subs, &mut seen);
    }
    let entries: Vec<String> = seen
        .iter()
        .map(|(initials, base)| format!("{initials} = {base}"))
        .collect();
    if entries.is_empty() {
        return Vec::new();
    }
    let lines = wrap(&entries, width);
    if lines.len() <= MAX_ROWS {
        return lines;
    }
    for keep in (0..entries.len()).rev() {
        let mut cand: Vec<String> = entries[..keep].to_vec();
        cand.push(format!("+{} more", entries.len() - keep));
        let lines = wrap(&cand, width);
        if lines.len() <= MAX_ROWS {
            return lines;
        }
    }
    Vec::new()
}

/// Green when working, amber when waiting, grey otherwise.
fn status_style(app: &App, s: State) -> Style {
    match s {
        State::Working => app.styles.fg(2),
        State::Waiting => app.styles.fg(3),
        State::Done => app.styles.fg(6),
        State::Idle => app.styles.dim(),
    }
}

/// The earlier-sessions selector: a title, then the earlier sessions in the
/// selected worktree from the scroll position, at most HIST_VISIBLE, each
/// labelled by its title or first message. The selected one is marked and
/// bold; the rest are dimmed.
fn history_rows(app: &App, w: i32, room: i32) -> Vec<Line<'static>> {
    let mut rows = vec![Line::from(Span::styled(
        clip("EARLIER SESSIONS", w),
        app.styles.title(),
    ))];
    if app.earlier.is_empty() {
        rows.push(Line::from(Span::styled(clip("none", w), app.styles.dim())));
    }
    rows.extend(
        app.earlier
            .iter()
            .skip(app.hist_back)
            .take(HIST_VISIBLE)
            .map(|e| {
                let selected = app.hist_sel.as_deref() == Some(e.path.as_str());
                let text = match app.labels.get(&e.path) {
                    Some(l) if !l.is_empty() => one_line(l, 0),
                    _ => e.id.clone(),
                };
                let row = format!("{} {}", if selected { "▸" } else { " " }, text);
                let style = if selected {
                    app.styles.bold()
                } else {
                    app.styles.dim()
                };
                Line::from(Span::styled(clip(&row, w), style))
            }),
    );
    fit(rows, room)
}

/// The conversation title, "CONVERSATION: <name> <-> team", and how far back
/// the chat is scrolled.
fn chat_header(app: &App) -> Line<'static> {
    if app.agents.is_empty() {
        return Line::from(Span::styled("CONVERSATION", app.styles.title()));
    }
    let ag = &app.agents[app.sel];
    let who = match &app.sub_sel {
        Some(p) => match App::find_sub_pub(&ag.subs, p) {
            Some(s) => format!("{} / {}", ag.name, s.name),
            None => ag.name.clone(),
        },
        None => ag.name.clone(),
    };
    let mut spans = vec![
        Span::styled(format!("CONVERSATION: {who}"), app.styles.title()),
        Span::raw(" <-> team"),
    ];
    if app.chat_back > 0 {
        spans.push(Span::styled(
            format!("  scrolled back {}", app.chat_back),
            app.styles.dim(),
        ));
    }
    Line::from(spans)
}

/// Bubbles that fit in `room` lines, newest at the bottom, and the pictures
/// of their senders. The newest `chat_back` messages are left out. Also
/// returns the first shown record index, how many are shown, and the total
/// record count, for the pane's scrollbar.
fn chat_rows(app: &App, w: i32, room: i32) -> (Vec<Line<'static>>, Vec<Slot>, usize, usize, usize) {
    let room = room.max(0) as usize;
    if app.agents.is_empty() {
        return (vec![Line::raw("no sessions yet")], Vec::new(), 0, 0, 0);
    }
    let ag = &app.agents[app.sel];
    let recs = &app.conversation().records;
    if recs.is_empty() {
        return (vec![Line::raw("no messages")], Vec::new(), 0, 0, 0);
    }
    let end = recs.len().saturating_sub(app.chat_back).max(1);
    let bw = (w * 3 / 4).max(16);
    let has_pic = app.pics.iter().any(|p| p.name == ag.dir());

    struct Block {
        lines: Vec<Line<'static>>,
        pic: bool,
    }
    let mut blocks: Vec<Block> = Vec::new();
    let mut used = 0usize;
    let mut first_shown = 0usize;
    for i in (0..end).rev() {
        let r = &recs[i];
        if app.hides_in_chat(r) {
            continue;
        }
        let (_, own) = sender_of(&ag.name, r);
        let pic = own && has_pic;
        let lines = bubble_lines(app, &ag.name, r, w, bw, pic);
        let n = lines.len();
        if used + n > room {
            // A bubble taller than the pane shows its first lines, so the sender
            // and time stay visible.
            if blocks.is_empty() && room > 0 {
                let mut first = lines;
                first.truncate(room);
                blocks.push(Block { lines: first, pic });
                used = room;
                first_shown = i;
            } else {
                first_shown = i + 1;
            }
            break;
        }
        blocks.push(Block { lines, pic });
        used += n;
    }
    let shown = blocks.len();
    let mut rows: Vec<Line<'static>> = Vec::with_capacity(room);
    for _ in used..room {
        rows.push(Line::default());
    }
    let mut slots = Vec::new();
    let mut y = rows.len() as i32;
    for bl in blocks.iter().rev() {
        if bl.pic {
            slots.push(Slot {
                name: ag.dir().to_string(),
                x: w - MINI_AVATAR_COLS,
                y,
                cols: MINI_AVATAR_COLS,
                rows: MINI_AVATAR_ROWS,
            });
        }
        let n = bl.lines.len() as i32;
        rows.extend(bl.lines.iter().cloned());
        y += n;
    }
    (rows, slots, first_shown, shown, recs.len())
}

/// One message: a sender and time line, then the text in a bordered box. The
/// agent's own messages sit on the right, everything else on the left. The box
/// is `bw` columns wide, in a `w`-wide row. `pic` reserves the right of the
/// head line for the agent's picture.
pub(super) fn bubble_lines(
    app: &App,
    name: &str,
    r: &Record,
    w: i32,
    bw: i32,
    pic: bool,
) -> Vec<Line<'static>> {
    let (sender, own) = sender_of(name, r);
    let colour = sender_colour(&sender);
    let stamp_s = stamp(r.time.as_ref());
    let head_w = display_width(&sender) as i32 + 2 + display_width(&stamp_s) as i32;

    let side = MINI_AVATAR_COLS + 1;
    let avail = if pic { w - side } else { w };
    let gap = avail - head_w;
    let right = own || pic;
    let mut head_spans: Vec<Span<'static>> = Vec::with_capacity(6);
    if right && gap > 0 {
        head_spans.push(Span::raw(" ".repeat(gap as usize)));
    }
    head_spans.push(Span::styled(sender, app.styles.bold_fg(colour)));
    head_spans.push(Span::raw("  "));
    head_spans.push(Span::styled(stamp_s, app.styles.dim()));
    if !right && gap > 0 {
        head_spans.push(Span::raw(" ".repeat(gap as usize)));
    }
    if pic {
        head_spans.push(Span::raw(" ".repeat(side as usize)));
    }
    let mut lines = vec![Line::from(head_spans)];

    let text = one_line(&preview(&r.text), 0);
    let no_text = text.is_empty();
    let body = if no_text { "(no text)" } else { text.as_str() };
    let border = app.styles.fg(colour);
    let inner_w = (bw - 2).max(0) as usize;
    lines.push(Line::from(Span::styled(
        format!("╭{}╮", "─".repeat(inner_w)),
        border,
    )));
    for l in wrap(body, bw - 4) {
        let lw = display_width(&l) as i32;
        let fill = (bw - 4 - lw).max(0) as usize;
        let mut spans = vec![Span::styled("│", border), Span::raw(" ")];
        if no_text {
            spans.push(Span::styled(l, app.styles.dim()));
        } else {
            spans.push(Span::raw(l));
        }
        spans.push(Span::raw(" ".repeat(fill + 1)));
        spans.push(Span::styled("│", border));
        lines.push(Line::from(spans));
    }
    lines.push(Line::from(Span::styled(
        format!("╰{}╯", "─".repeat(inner_w)),
        border,
    )));

    // Place the box in the w-wide row: right for the agent's own messages, left otherwise.
    if w > bw {
        let pad = Span::raw(" ".repeat((w - bw) as usize));
        for line in lines.iter_mut().skip(1) {
            if own {
                let mut spans = vec![pad.clone()];
                spans.extend(std::mem::take(&mut line.spans));
                line.spans = spans;
            } else {
                line.spans.push(pad.clone());
            }
        }
    }
    lines
}

/// Names the sender of a transcript record and reports whether it is the
/// agent's own message.
fn sender_of(name: &str, r: &Record) -> (String, bool) {
    match r.role.as_str() {
        "assistant" => (name.to_string(), true),
        "user" => ("user".to_string(), false),
        "irc:incoming" => ("irc".to_string(), false),
        "toolResult" => ("tool".to_string(), false),
        other => (other.to_string(), false),
    }
}

/// The colour of a sender's name and bubble border. Agent names get a colour
/// hashed from the name; the other roles are grey.
pub(super) fn sender_colour(sender: &str) -> u8 {
    match sender {
        "user" | "irc" | "tool" => 8,
        _ => NAME_COLOURS[(fnv1a(sender) % NAME_COLOURS.len() as u32) as usize],
    }
}

/// The selected session: name, key, pid, state, working directory, transcript,
/// start and last write time.
fn session_rows(app: &App, w: i32, room: i32) -> Vec<Line<'static>> {
    if app.agents.is_empty() {
        return vec![Line::from(clip("no sessions", w))];
    }
    let ag = &app.agents[app.sel];
    let transcript = if ag.session.path.is_empty() {
        "none"
    } else {
        ag.session.path.as_str()
    };
    let mut rows: Vec<Line<'static>> = vec![
        Line::from(Span::styled(
            clip(&format!("SESSION {}", ag.name), w),
            app.styles.title(),
        )),
        Line::from(clip(&kv("key", &ag.key), w)),
        Line::from(clip(&kv("pid", &ag.pid.to_string()), w)),
        Line::from(clip(&kv("state", ag.state.as_str()), w)),
        Line::from(clip(
            &kv("model", if ag.model.is_empty() { "-" } else { &ag.model }),
            w,
        )),
        Line::from(clip(&kv("cwd", &ag.cwd), w)),
        Line::from(clip(&kv("transcript", transcript), w)),
        Line::from(clip(&kv("started", &stamp(ag.session.started.as_ref())), w)),
        Line::from(clip(&kv("modified", &stamp_system(ag.session.modified)), w)),
    ];
    let skip = app.sess_back.min(rows.len());
    rows.drain(0..skip);
    fit(rows, room)
}

/// One labelled detail row.
fn kv(k: &str, v: &str) -> String {
    format!("{k:<11} {v}")
}

/// The status line: the last poll error, if any.
fn err_line(app: &App, err: &str, width: i32) -> Line<'static> {
    Line::from(Span::styled(
        format!("error: {}", one_line(err, width.max(0) as usize)),
        app.styles.err(),
    ))
}

/// Truncates rows to `n` lines.
fn fit(mut rows: Vec<Line<'static>>, n: i32) -> Vec<Line<'static>> {
    let n = n.max(0) as usize;
    if rows.len() > n {
        rows.truncate(n);
    }
    rows
}

/// Draws one line of text in `area`, clipped at the area's edges.
fn draw_line(frame: &mut Frame, area: Rect, line: Line<'static>) {
    let area = area.intersection(frame.area());
    if area.is_empty() {
        return;
    }
    frame.render_widget(Paragraph::new(line), area);
}

/// A rectangle clamped to non-negative coordinates.
fn rect(x: i32, y: i32, w: i32, h: i32) -> Rect {
    Rect::new(
        x.max(0) as u16,
        y.max(0) as u16,
        w.max(0) as u16,
        h.max(0) as u16,
    )
}
