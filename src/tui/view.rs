//! Rendering for the two views. The board view is the default: a top bar, the
//! agents pane (each agent a selectable card, the selected one marked by a
//! thick green bar on its left), the selected session's conversation as
//! chat, and the selected session's details, plus a full-width TIMELINE
//! pane underneath with one lane per agent. The list view has the session
//! list on the left and the selected session's details and conversation on
//! the right.

use std::time::{Duration, SystemTime};

use chrono::Local;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Paragraph};
use ratatui::Frame;

use super::avatar::{
    self, Placement, Slot, AVATAR_COLS, AVATAR_ROWS, MINI_AVATAR_COLS, MINI_AVATAR_ROWS,
};
use super::text::{
    clip, display_width, fnv1a, one_line, preview, stamp, stamp_system, wrap,
};
use super::{App, AGENTS_W, HINTS_BOARD, HINTS_CHAT, MAX_LIST, SESSION_W, STACK_BELOW};
use crate::model::Agent;
use crate::sessions::Record;
use crate::status::State;

/// Colours a sender's name and bubble border take. A name keeps its colour
/// across runs.
const NAME_COLOURS: [u8; 12] = [2, 3, 4, 5, 6, 1, 9, 10, 11, 12, 13, 14];

/// Height of one agent card in the agents pane: four content rows (name,
/// cwd, state badge, newest message) between blank padding rows.
const CARD_H: i32 = 6;

/// Renders the app's current view into `frame` and returns the avatar
/// placements of the frame.
pub(super) fn render(app: &App, frame: &mut Frame) -> Vec<Placement> {
    if app.board_mode {
        board_view(app, frame)
    } else {
        list_view(app, frame);
        Vec::new()
    }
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
    let body_h = (height - 2 - err_h - tl_h).max(6); // top bar and hints take two lines

    draw_line(frame, rect(0, 0, width, 1), top_bar(app));
    let placements = body(app, frame, 1, body_h);
    timeline_pane(app, frame, 0, 1 + body_h, width, tl_h);
    if let Some(err) = &app.err {
        draw_line(frame, rect(0, 1 + body_h + tl_h, width, 1), err_line(app, err, width));
    }
    let hints = if app.chat_focus { HINTS_CHAT } else { HINTS_BOARD };
    draw_line(
        frame,
        rect(0, height - 1, width, 1),
        Line::from(clip(hints, width)),
    );
    placements
}

/// The count of running sessions and the current time.
fn top_bar(app: &App) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("AGENTS [{}]", app.agents.len()), app.styles.bold()),
        Span::raw(format!("  {}", Local::now().format("%H:%M:%S"))),
    ])
}

/// Draws the agents, conversation and session panes in h lines, starting at
/// line `top`: side by side, or stacked when the terminal is narrow. Also
/// returns the agent and conversation pictures.
fn body(app: &App, frame: &mut Frame, top: i32, h: i32) -> Vec<Placement> {
    let width = frame.area().width as i32;
    let (agent_w, agents_h) = agents_pane(app, width, h);
    let mut imgs = Vec::new();
    if width < STACK_BELOW {
        // The conversation keeps at least 10 lines; agents and session yield first.
        let sess_h = 9.min(h / 4);
        let chat_h = h - agents_h - sess_h;
        imgs.extend(agent_pane(app, frame, 0, top, width, agents_h));
        let chat_slots = chat_pane(app, frame, 0, top + agents_h, width, chat_h);
        imgs.extend(avatar::place(&chat_slots, 0, top + agents_h, width, chat_h, &app.pics));
        draw_pane(
            frame,
            0,
            top + agents_h + chat_h,
            width,
            sess_h,
            app.styles.border(),
            session_rows(app, width - 2, sess_h - 2),
        );
        return imgs;
    }
    let right_w = SESSION_W.min(width / 3);
    let mid_w = width - agent_w - right_w;
    imgs.extend(agent_pane(app, frame, 0, top, agent_w, agents_h));
    let chat_slots = chat_pane(app, frame, agent_w, top, mid_w, h);
    imgs.extend(avatar::place(&chat_slots, agent_w, top, mid_w, h, &app.pics));
    draw_pane(
        frame,
        agent_w + mid_w,
        top,
        right_w,
        h,
        app.styles.border(),
        session_rows(app, right_w - 2, h - 2),
    );
    imgs
}

/// The width and height of the agents pane in a board body h lines tall.
/// Wide terminals cap it at 40% of the width and AGENTS_W columns; stacked,
/// it takes its cards' rows and at most half of the body.
fn agents_pane(app: &App, width: i32, h: i32) -> (i32, i32) {
    if width < STACK_BELOW {
        let cards_h = CARD_H * app.agents.len() as i32 + 2;
        return (width, cards_h.min(h / 2).max(3));
    }
    (AGENTS_W.min(width * 2 / 5), h)
}

/// Draws the bordered agents pane at (x, y), w x h, with one card per agent,
/// and returns the cards' avatar placements.
fn agent_pane(app: &App, frame: &mut Frame, x: i32, y: i32, w: i32, h: i32) -> Vec<Placement> {
    let area = rect(x, y, w, h).intersection(frame.area());
    if area.is_empty() {
        return Vec::new();
    }
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(app.styles.border());
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.is_empty() {
        return Vec::new();
    }
    agent_cards(app, frame, inner)
}

/// One card per session inside the agents pane's inner area: avatar and
/// name, cwd, the state badge, and the newest message. No card is bordered;
/// the selected card alone carries a short thick green bar on its left,
/// spanning its content rows. Cards are windowed so the selected one stays
/// visible.
fn agent_cards(app: &App, frame: &mut Frame, area: Rect) -> Vec<Placement> {
    if area.is_empty() {
        return Vec::new();
    }
    if app.agents.is_empty() {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                clip("no sessions yet", area.width as i32),
                app.styles.dim(),
            ))),
            area,
        );
        return Vec::new();
    }
    let card_w = area.width as i32;
    let visible = ((area.height as i32) / CARD_H).max(1) as usize;
    let start = if app.sel >= visible { app.sel - visible + 1 } else { 0 };
    let end = (start + visible).min(app.agents.len());
    let mut imgs = Vec::new();
    for (n, i) in (start..end).enumerate() {
        let y = area.y as i32 + n as i32 * CARD_H;
        if y + CARD_H > area.y as i32 + area.height as i32 {
            break;
        }
        let ag = &app.agents[i];
        let selected = i == app.sel;
        let card = rect(area.x as i32, y, card_w, CARD_H);
        // Content inset by one cell on every side for every card alike, so
        // avatar and text keep their positions when the selection moves.
        let inner = rect(
            card.x as i32 + 1,
            card.y as i32 + 1,
            (card_w - 2).max(0),
            CARD_H - 2,
        );
        if selected {
            // The selection mark: a thick bar on the left, only as tall as
            // the card's content rows, capped with rounded corners.
            let last_row = inner.y + inner.height - 1;
            for row in inner.y..inner.y + inner.height {
                let symbol = if row == inner.y {
                    "╭"
                } else if row == last_row {
                    "╰"
                } else {
                    "█"
                };
                if let Some(cell) = frame.buffer_mut().cell_mut((card.x, row)) {
                    cell.set_symbol(symbol);
                    cell.set_style(app.styles.selection_bar());
                }
            }
        }
        if inner.width == 0 {
            continue;
        }
        let w = inner.width as i32;
        let pad = " ".repeat(AVATAR_COLS as usize + 1);
        let name = clip(&format!("{pad}{}", ag.name), w);
        let label = clip(&badge(ag.state), w - pad.len() as i32);
        let mut badge_spans = vec![Span::raw(clip(&pad, w))];
        if !label.is_empty() {
            badge_spans.push(Span::styled(label, badge_style(app, ag.state)));
        }
        let last = clip(&format!("{pad}↳ {}", last_text(ag)), w);
        // The full cwd under the name, for every agent alike: titled
        // sessions get their worktree spelled out under the task title,
        // untitled ones (name == dir fallback) under the dir name.
        let dir_line = Line::from(Span::styled(
            clip(&format!("{pad}{}", ag.cwd), w),
            app.styles.dim(),
        ));
        let rows = vec![
            Line::from(Span::styled(name, app.styles.bold())),
            dir_line,
            Line::from(badge_spans),
            Line::from(last),
        ];
        frame.render_widget(Paragraph::new(rows), inner);
        let slot = Slot {
            name: ag.dir().to_string(),
            x: 0,
            y: 0,
            cols: AVATAR_COLS,
            rows: AVATAR_ROWS,
        };
        imgs.extend(avatar::place(
            &[slot],
            card.x as i32,
            card.y as i32,
            card.width as i32,
            card.height as i32,
            &app.pics,
        ));
    }
    imgs
}

/// Column width of the timeline lane labels (worktree dir names).
const TL_GUTTER: i32 = 14;
/// Most lanes the strip timeline shows at once; the rest window around the
/// selection like the agent cards.
const TL_MAX_LANES: i32 = 8;
/// Most lanes the expanded timeline shows at once (two rows per lane).
const TL_EXPANDED_MAX_LANES: i32 = 12;

/// Height of the timeline pane. Strip: border, axis row, and one row per
/// visible lane, capped at a third of the screen. Expanded (`t`): two rows
/// per lane plus axis and legend, up to three fifths of the screen.
fn timeline_height(app: &App, frame_h: i32) -> i32 {
    let strip = ((app.agents.len() as i32).min(TL_MAX_LANES) + 3).min((frame_h / 3).max(3));
    if !app.tl_expanded {
        return strip;
    }
    let want = (app.agents.len() as i32).min(TL_EXPANDED_MAX_LANES) * 3 + 3;
    let cap = (frame_h * 3 / 5).max(strip);
    want.min(cap)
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
    for ag in &app.agents {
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
    let t1 = if t1.duration_since(t0).is_ok_and(|d| d < Duration::from_secs(60)) {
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
    let rel = t.duration_since(t0).map(|d| d.as_millis() as i128).unwrap_or(0);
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

/// Draws the full-width timeline pane at (x, y), w x h: a time axis and one
/// lane per agent — a faint track to now, a heavy activity bar in the
/// state's colour, and a marker per conversation record.
fn timeline_pane(app: &App, frame: &mut Frame, x: i32, y: i32, w: i32, h: i32) {
    let area = rect(x, y, w, h).intersection(frame.area());
    if area.is_empty() {
        return;
    }
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(app.styles.border())
        .title(" TIMELINE ");
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.is_empty() {
        return;
    }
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
    rows.push(Line::from(vec![
        Span::raw(" ".repeat(TL_GUTTER as usize)),
        Span::styled(axis_text, app.styles.dim()),
    ]));
    // Rows left under the axis: in expanded mode each lane takes three rows
    // (bar, detail, spacer) and the last row is the legend.
    let lane_room = if app.tl_expanded {
        ((inner.height as i32 - 2).max(0) / 3) as usize
    } else {
        (inner.height as i32 - 1).max(0) as usize
    };
    for line in timeline_lanes(app, plot_w, range, lane_room, app.tl_expanded) {
        rows.push(line);
    }
    if app.tl_expanded {
        rows.push(Line::from(Span::styled(
            clip(
                "● user  ◆ assistant  ▲ toolResult  ━ active  ─ idle track  (t to collapse)",
                inner.width as i32,
            ),
            app.styles.dim(),
        )));
    }
    frame.render_widget(Paragraph::new(rows), inner);
}

/// One lane row per visible agent, windowed around the selection.
fn timeline_lanes(
    app: &App,
    plot_w: i32,
    range: Option<(SystemTime, SystemTime)>,
    lane_room: usize,
    expanded: bool,
) -> Vec<Line<'static>> {
    let max_lanes = if expanded {
        TL_EXPANDED_MAX_LANES as usize
    } else {
        TL_MAX_LANES as usize
    };
    let visible = max_lanes.min(app.agents.len()).min(lane_room);
    if app.agents.is_empty() || plot_w <= 0 {
        return vec![Line::from(Span::styled(
            "no sessions yet",
            app.styles.dim(),
        ))];
    }
    let start = if app.sel >= visible && visible > 0 {
        app.sel - visible + 1
    } else {
        0
    };
    let end = (start + visible).min(app.agents.len());
    let mut rows = Vec::new();
    for i in start..end {
        let ag = &app.agents[i];
        let dir = ag.dir();
        let label = clip(dir, TL_GUTTER - 1);
        let label = format!("{label:<width$}", width = TL_GUTTER as usize);
        let label_style = if i == app.sel {
            app.styles.bold()
        } else {
            app.styles.fg(sender_colour(dir))
        };
        let mut spans = vec![Span::styled(label, label_style)];
        let Some((t0, t1)) = range else {
            spans.push(Span::styled("— no times", app.styles.dim()));
            rows.push(Line::from(spans));
            continue;
        };
        let mut cells: Vec<(char, Style)> = vec![('─', app.styles.dim()); plot_w as usize];
        if expanded && plot_w > 2 {
            // Vertical gridlines under the axis ticks.
            for q in [1i32, 2, 3] {
                cells[(plot_w * q / 4) as usize] = ('┆', app.styles.dim());
            }
        }
        if let (Some(start_t), Some(last_t)) = (agent_start(ag), agent_last(ag)) {
            let xa = tl_pos(start_t, t0, t1, plot_w);
            let xb = tl_pos(last_t, t0, t1, plot_w);
            let bar_style = badge_style(app, ag.state);
            for cx in xa..=xb {
                cells[cx as usize] = ('━', if i == app.sel { bar_style.add_modifier(ratatui::style::Modifier::BOLD) } else { bar_style });
            }
            // One marker per conversation record, by role.
            for r in ag.session.records.iter() {
                let Some(rt) = rec_time(r) else { continue };
                let (glyph, style) = match r.role.as_str() {
                    "user" => ('●', app.styles.fg(7)),
                    "assistant" => ('◆', app.styles.fg(2)),
                    "toolResult" => ('▲', app.styles.fg(6)),
                    _ => ('■', app.styles.dim()),
                };
                cells[tl_pos(rt, t0, t1, plot_w) as usize] = (glyph, style);
            }
            // State icon at the last activity, and a tick at now when the
            // agent has been quiet since.
            let icon = match ag.state {
                State::Working => '●',
                State::Waiting => '◆',
                State::Idle => '○',
            };
            cells[xb as usize] = (icon, bar_style);
            let xn = tl_pos(SystemTime::now(), t0, t1, plot_w);
            if xn > xb && ag.state == State::Idle {
                cells[xn as usize] = ('│', app.styles.dim());
            }
        } else {
            spans.push(Span::styled("— no times", app.styles.dim()));
            rows.push(Line::from(spans));
            continue;
        }
        // Group consecutive cells of equal style into spans.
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
        rows.push(Line::from(spans));
        if expanded {
            rows.push(timeline_detail(app, ag, plot_w));
            if i + 1 < end {
                rows.push(Line::raw(""));
            }
        }
    }
    rows
}

/// Compact duration: `45s`, `12m`, `1h05m`.
fn dur_fmt(d: Duration) -> String {
    let s = d.as_secs();
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m", s / 60)
    } else {
        format!("{}h{:02}m", s / 3600, (s % 3600) / 60)
    }
}

/// The expanded mode's second lane row: the newest record and how long the
/// session has been active.
fn timeline_detail(app: &App, ag: &Agent, plot_w: i32) -> Line<'static> {
    let detail = match ag.session.records.last() {
        Some(r) => format!(
            "↳ {} · {} · {}",
            r.role,
            one_line(&preview(&r.text), 0),
            stamp(r.time.as_ref())
        ),
        None => "↳ no messages".to_string(),
    };
    let detail = match (agent_start(ag), agent_last(ag)) {
        (Some(s), Some(l)) if l > s => format!("{detail} · {}", dur_fmt(l.duration_since(s).unwrap_or_default())),
        _ => detail,
    };
    Line::from(vec![
        Span::raw(" ".repeat(TL_GUTTER as usize)),
        Span::styled(clip(&detail, plot_w), app.styles.dim()),
    ])
}

/// The start of the session's newest message, or "no messages".
fn last_text(ag: &Agent) -> String {
    match ag.session.records.last() {
        None => "no messages".to_string(),
        Some(r) => one_line(&preview(&r.text), 0),
    }
}

/// The session's state with an icon, "[● WORKING]" style: filled circle
/// when working, diamond when waiting, hollow circle when idle. Plain
/// geometric glyphs, present in common terminal fonts.
fn badge(s: State) -> String {
    let icon = match s {
        State::Working => "●",
        State::Waiting => "◆",
        State::Idle => "○",
    };
    format!("[{icon} {}]", s.as_str().to_uppercase())
}

/// Green when working, amber when waiting, grey otherwise.
fn badge_style(app: &App, s: State) -> Style {
    match s {
        State::Working => app.styles.fg(2),
        State::Waiting => app.styles.fg(3),
        State::Idle => app.styles.dim(),
    }
}

/// The selected session's conversation in a bordered pane, w x h: the title,
/// the bubbles, and a disabled input line. The border is highlighted while
/// the chat has focus. Returns the avatar slots relative to the pane's border.
fn chat_pane(app: &App, frame: &mut Frame, x: i32, y: i32, w: i32, h: i32) -> Vec<Slot> {
    let border = if app.chat_focus {
        app.styles.focus_border()
    } else {
        app.styles.border()
    };
    let (bubbles, mut slots) = chat_rows(app, w - 2, h - 4);
    let mut rows = Vec::with_capacity(bubbles.len() + 2);
    rows.push(chat_header(app));
    rows.extend(bubbles);
    for s in &mut slots {
        s.y += 1; // the header line
    }
    rows.push(Line::from(Span::styled(
        clip("Send message to active group...", w - 2),
        app.styles.dim(),
    )));
    draw_pane(frame, x, y, w, h, border, rows);
    slots
}

/// The conversation title, "CONVERSATION: <name> <-> team", and how far back
/// the chat is scrolled.
fn chat_header(app: &App) -> Line<'static> {
    if app.agents.is_empty() {
        return Line::from(Span::styled("CONVERSATION", app.styles.bold()));
    }
    let ag = &app.agents[app.sel];
    let mut spans = vec![
        Span::styled(format!("CONVERSATION: {}", ag.name), app.styles.bold()),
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

/// Bubbles that fit in `room` lines, newest at the bottom, and the pictures of
/// their senders. The newest `chat_back` messages are left out.
fn chat_rows(app: &App, w: i32, room: i32) -> (Vec<Line<'static>>, Vec<Slot>) {
    let room = room.max(0) as usize;
    if app.agents.is_empty() {
        return (vec![Line::raw("no sessions yet")], Vec::new());
    }
    let ag = &app.agents[app.sel];
    let recs = &ag.session.records;
    if recs.is_empty() {
        return (vec![Line::raw("no messages")], Vec::new());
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
    for i in (0..end).rev() {
        let r = &recs[i];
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
            }
            break;
        }
        blocks.push(Block { lines, pic });
        used += n;
    }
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
    (rows, slots)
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
    let rows: Vec<Line<'static>> = vec![
        Line::from(Span::styled(
            clip(&format!("SESSION {}", ag.name), w),
            app.styles.bold(),
        )),
        Line::from(clip(&kv("key", &ag.key), w)),
        Line::from(clip(&kv("pid", &ag.pid.to_string()), w)),
        Line::from(clip(&kv("state", ag.state.as_str()), w)),
        Line::from(clip(&kv("cwd", &ag.cwd), w)),
        Line::from(clip(&kv("transcript", transcript), w)),
        Line::from(clip(&kv("started", &stamp(ag.session.started.as_ref())), w)),
        Line::from(clip(&kv("modified", &stamp_system(ag.session.modified)), w)),
    ];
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

/// The session rows, windowed so the selected row stays visible.
fn list_rows(app: &App, w: i32, h: i32) -> Vec<Line<'static>> {
    if app.agents.is_empty() {
        return vec![Line::from(clip("no sessions", w))];
    }
    if h <= 0 {
        return Vec::new();
    }
    let start = if app.sel >= h as usize {
        app.sel - h as usize + 1
    } else {
        0
    };
    let end = (start + h as usize).min(app.agents.len());
    let mut rows = Vec::with_capacity(end - start);
    for i in start..end {
        let ag = &app.agents[i];
        let row = clip(
            &format!("{:<8} {:<7} {}", ag.state.as_str(), ag.pid, ag.name),
            w,
        );
        if i == app.sel {
            rows.push(Line::from(Span::styled(row, app.styles.sel())));
        } else {
            rows.push(Line::from(row));
        }
    }
    rows
}

/// The last `h` lines of the selected session: header, transcript, then the
/// newest conversation messages that fit.
fn detail_rows(app: &App, w: i32, h: i32) -> Vec<Line<'static>> {
    if app.agents.is_empty() {
        return Vec::new();
    }
    let ag = &app.agents[app.sel];
    let mut lines: Vec<Line<'static>> = Vec::new();
    lines.push(Line::from(Span::styled(
        clip(&format!("{}  {}", ag.name, ag.key), w),
        app.styles.bold(),
    )));
    lines.push(Line::from(clip(
        &format!("state {}   pid {}", ag.state.as_str(), ag.pid),
        w,
    )));
    lines.push(Line::from(clip(&format!("cwd {}", ag.cwd), w)));
    let transcript = if ag.session.path.is_empty() {
        "none".to_string()
    } else {
        ag.session.path.clone()
    };
    lines.push(Line::from(clip(&format!("transcript {transcript}"), w)));
    lines.push(Line::default());
    lines.push(Line::from(Span::styled(
        clip(&format!("conversation ({})", ag.session.records.len()), w),
        app.styles.bold(),
    )));

    let room = (h - lines.len() as i32).max(0);
    lines.extend(tail_convo(&ag.session.records, w, room));
    let h = h.max(0) as usize;
    if lines.len() > h {
        let drop = lines.len() - h;
        lines.drain(0..drop);
    }
    lines
}

/// The newest messages that fit in `room` lines, oldest first.
fn tail_convo(recs: &[Record], w: i32, room: i32) -> Vec<Line<'static>> {
    if room <= 0 {
        return Vec::new();
    }
    let mut tail: Vec<Line<'static>> = recs
        .iter()
        .rev()
        .take(room as usize)
        .map(|r| convo_line(r, w))
        .collect();
    tail.reverse();
    tail
}

fn convo_line(r: &Record, w: i32) -> Line<'static> {
    let line = format!(
        "  {}  {:<13} {}",
        stamp(r.time.as_ref()),
        r.role,
        one_line(&preview(&r.text), 0)
    );
    Line::from(clip(&line, w))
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

/// Draws rows inside a rounded border of total size w x h at (x, y).
fn draw_pane(
    frame: &mut Frame,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    border: Style,
    rows: Vec<Line<'static>>,
) {
    let area = rect(x, y, w, h).intersection(frame.area());
    if area.is_empty() {
        return;
    }
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(border);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if !inner.is_empty() {
        frame.render_widget(Paragraph::new(rows), inner);
    }
}

/// The list view: the session list on the left, the selected session's
/// details and conversation on the right, and the error line underneath.
fn list_view(app: &App, frame: &mut Frame) {
    let width = frame.area().width as i32;
    let height = frame.area().height as i32;
    if width == 0 {
        return;
    }
    let left_w = MAX_LIST.min(width / 3);
    let right_w = width - left_w;
    let body_h = (height - 1).max(3); // last line is the status
    let inner_h = body_h - 2; // minus the border

    draw_pane(
        frame,
        0,
        0,
        left_w,
        body_h,
        app.styles.border(),
        list_rows(app, left_w - 2, inner_h),
    );
    draw_pane(
        frame,
        left_w,
        0,
        right_w,
        body_h,
        app.styles.border(),
        detail_rows(app, right_w - 2, inner_h),
    );
    if let Some(err) = &app.err {
        draw_line(frame, rect(0, body_h, width, 1), err_line(app, err, width));
    }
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
