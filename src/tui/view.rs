//! Rendering for the two views. The board view is the default: a top bar, a
//! kanban row of state lanes, then three panes: agents, the selected
//! session's conversation as chat, and the selected session's details. The
//! list view has the session list on the left and the selected session's
//! details and conversation on the right.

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
use crate::board::{self, Column};
use crate::model::Agent;
use crate::sessions::Record;
use crate::status::State;

/// Colours a sender's name and bubble border take. A name keeps its colour
/// across runs.
const NAME_COLOURS: [u8; 12] = [2, 3, 4, 5, 6, 1, 9, 10, 11, 12, 13, 14];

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

/// Draws the top bar, the kanban row, the three panes, the error line when
/// there is one, and the key hints. Also returns the agent pictures.
fn board_view(app: &App, frame: &mut Frame) -> Vec<Placement> {
    let width = frame.area().width as i32;
    let height = frame.area().height as i32;
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let stacked = width < STACK_BELOW;
    let mut kanban_h = (height / 5).max(5);
    if stacked {
        kanban_h = 1;
    }
    let err_h = if app.err.is_some() { 1 } else { 0 };
    let body_h = (height - kanban_h - 2 - err_h).max(6); // top bar and hints take two lines
    let top = 1 + kanban_h; // the top bar is one line

    draw_line(frame, rect(0, 0, width, 1), top_bar(app));
    let mut placements = kanban(app, frame, 1, kanban_h);
    placements.extend(body(app, frame, top, body_h));
    if let Some(err) = &app.err {
        draw_line(frame, rect(0, top + body_h, width, 1), err_line(app, err, width));
    }
    let hints = if app.chat_focus { HINTS_CHAT } else { HINTS_BOARD };
    draw_line(
        frame,
        rect(0, top + body_h + err_h, width, 1),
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

/// Draws one pane per lane, h lines tall. In a stacked layout (h == 1) it is
/// one line of lane counts.
fn kanban(app: &App, frame: &mut Frame, y0: i32, h: i32) -> Vec<Placement> {
    let width = frame.area().width as i32;
    let cols = board::columns(&app.agents);
    if h == 1 {
        let parts: Vec<String> = cols
            .iter()
            .map(|c| format!("{} ({})", lane_label(c.state), c.agents.len()))
            .collect();
        draw_line(frame, rect(0, y0, width, 1), Line::from(clip(&parts.join(" · "), width)));
        return Vec::new();
    }
    let (sel_c, sel_r) = match app.board_pos(&cols) {
        Some((c, r)) => (Some(c), r as i32),
        None => (None, -1),
    };
    let n = cols.len().max(1) as i32;
    let lane_w = (width / n).max(4);
    let mut imgs = Vec::new();
    let mut x = 0;
    for (c, col) in cols.iter().enumerate() {
        let w = if c == cols.len() - 1 {
            width - lane_w * (n - 1)
        } else {
            lane_w
        };
        let sel = if Some(c) == sel_c { sel_r } else { -1 };
        let header = Line::from(Span::styled(
            format!("{} ({})", lane_label(col.state), col.agents.len()),
            app.styles.bold(),
        ));
        let (cards, dirs) = cards(app, col, sel, w - 2, h - 3);
        let mut rows = Vec::with_capacity(1 + cards.len());
        rows.push(header);
        rows.extend(cards);
        draw_pane(frame, x, y0, w, h, app.styles.border(), rows);
        let slots: Vec<Slot> = dirs
            .into_iter()
            .enumerate()
            .map(|(i, name)| Slot {
                name,
                x: 0,
                y: 1 + i as i32,
                cols: MINI_AVATAR_COLS,
                rows: MINI_AVATAR_ROWS,
            })
            .collect();
        imgs.extend(avatar::place(&slots, x, y0, w, h, &app.pics));
        x += w;
    }
    imgs
}

/// The lane's session rows and their worktree dirs, windowed so the row
/// `sel` (an index into the lane, -1 for none) stays visible. Each row leaves
/// room at its left for the agent's picture.
fn cards(app: &App, col: &Column, sel: i32, w: i32, h: i32) -> (Vec<Line<'static>>, Vec<String>) {
    if h <= 0 {
        return (Vec::new(), Vec::new());
    }
    let start = if sel >= h { (sel - h + 1) as usize } else { 0 };
    let end = (start + h as usize).min(col.agents.len());
    if start >= end {
        return (Vec::new(), Vec::new());
    }
    let pad = " ".repeat(MINI_AVATAR_COLS as usize + 1); // the picture's cells, then a space
    let mut rows = Vec::with_capacity(end - start);
    let mut dirs = Vec::with_capacity(end - start);
    for i in start..end {
        let ag = &app.agents[col.agents[i]];
        let row = clip(
            &format!("{:<7} {}", ag.pid, ag.dir()),
            w - pad.len() as i32,
        );
        let mut spans = vec![Span::raw(pad.clone())];
        if i as i32 == sel {
            spans.push(Span::styled(row, app.styles.sel()));
        } else {
            spans.push(Span::raw(row));
        }
        rows.push(Line::from(spans));
        dirs.push(ag.dir().to_string());
    }
    (rows, dirs)
}

/// Draws the agents, conversation and session panes in h lines, starting at
/// line `top`: side by side, or stacked when the terminal is narrow. Also
/// returns the agent and conversation pictures.
fn body(app: &App, frame: &mut Frame, top: i32, h: i32) -> Vec<Placement> {
    let width = frame.area().width as i32;
    let (agent_w, agents_h) = agents_pane(app, width, h);
    let agent_slots: Vec<Slot> = app
        .agents
        .iter()
        .enumerate()
        .map(|(k, ag)| Slot {
            name: ag.dir().to_string(),
            x: 0,
            y: 3 * k as i32,
            cols: AVATAR_COLS,
            rows: AVATAR_ROWS,
        })
        .collect();
    let mut imgs = Vec::new();
    if width < STACK_BELOW {
        // The conversation keeps at least 10 lines; agents and session yield first.
        let sess_h = 9.min(h / 4);
        let chat_h = h - agents_h - sess_h;
        draw_pane(
            frame,
            0,
            top,
            width,
            agents_h,
            app.styles.border(),
            agent_rows(app, width - 2, agents_h - 2),
        );
        imgs.extend(avatar::place(&agent_slots, 0, top, width, agents_h, &app.pics));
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
    draw_pane(
        frame,
        0,
        top,
        agent_w,
        agents_h,
        app.styles.border(),
        agent_rows(app, agent_w - 2, agents_h - 2),
    );
    imgs.extend(avatar::place(&agent_slots, 0, top, agent_w, agents_h, &app.pics));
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
/// Stacked, it takes its rows and at most 40% of the body.
fn agents_pane(app: &App, width: i32, h: i32) -> (i32, i32) {
    if width < STACK_BELOW {
        return (width, (3 * app.agents.len() as i32 + 2).min(h * 4 / 10));
    }
    (AGENTS_W.min(width / 3), h)
}

/// One 3-line card per session: avatar and name, the state badge, and the
/// newest message. The selected session's card is marked.
fn agent_rows(app: &App, w: i32, room: i32) -> Vec<Line<'static>> {
    let pad_n = (AVATAR_COLS + 1) as usize;
    let pad = " ".repeat(pad_n);
    let mut rows: Vec<Line<'static>> = Vec::with_capacity(3 * app.agents.len());
    for (i, ag) in app.agents.iter().enumerate() {
        let selected = i == app.sel;
        let head_prefix = format!("{pad}{}", ag.name);
        let full = if selected {
            clip(&format!("{head_prefix} <-- SELECTED"), w)
        } else {
            clip(&head_prefix, w)
        };
        let mut spans = Vec::new();
        if full.len() <= head_prefix.len() {
            spans.push(Span::styled(full, app.styles.bold()));
        } else {
            let (head, marker) = full.split_at(head_prefix.len());
            spans.push(Span::styled(head.to_string(), app.styles.bold()));
            spans.push(Span::styled(marker.to_string(), app.styles.err()));
        }
        rows.push(Line::from(spans));

        let mut badge_spans = vec![Span::raw(pad.clone())];
        let label = clip(&badge(ag.state), w - pad_n as i32);
        if !label.is_empty() {
            badge_spans.push(Span::styled(label, badge_style(app, ag.state)));
        }
        rows.push(Line::from(badge_spans));

        rows.push(Line::from(clip(
            &format!("{pad}↳ {}", last_text(ag)),
            w,
        )));
    }
    fit(rows, room)
}

/// The start of the session's newest message, or "no messages".
fn last_text(ag: &Agent) -> String {
    match ag.session.records.last() {
        None => "no messages".to_string(),
        Some(r) => one_line(&preview(&r.text), 0),
    }
}

/// The session's state in capitals, "[* WORKING]" style.
fn badge(s: State) -> String {
    format!("[* {}]", s.as_str().to_uppercase())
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

/// The kanban header of a lane.
fn lane_label(lane: State) -> &'static str {
    match lane {
        State::Working => "Working",
        State::Waiting => "Waiting",
        State::Idle => "Idle",
    }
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
