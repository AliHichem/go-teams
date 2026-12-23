// Package tui shows the team state in two modes. The board view is the default:
// a top bar, a kanban row of state lanes, then three panes: agents, the selected
// task's conversation as chat, and the selected task. The list view has the task
// list on the left and the selected task's events and owner conversation on the
// right. Tab switches between them. Terminals narrower than stackBelow stack the
// board panes. The feed is polled, so new log lines and transcript messages
// appear without a restart.
package tui

import (
	"fmt"
	"path/filepath"
	"strings"
	"time"
	"unicode/utf8"

	tea "charm.land/bubbletea/v2"
	"github.com/charmbracelet/lipgloss"

	"go-teams/internal/board"
	"go-teams/internal/feed"
	"go-teams/internal/model"
	"go-teams/internal/sessions"
	"go-teams/internal/status"
	"go-teams/internal/worklog"
)

const (
	pollEvery  = 500 * time.Millisecond
	maxList    = 40  // list view left pane width cap, columns
	previewB   = 512 // bytes of a message shown per conversation line
	stackBelow = 100 // board panes stack vertically narrower than this, columns
	agentsW    = 40  // board agents pane width cap, columns
	taskW      = 36  // board task pane width cap, columns
	hintsBoard = "[Tab] Switch Pane  [^/v] Navigate  [c] Chat  [q] Quit"
	hintsChat  = "[^/v] Scroll  [c/esc] Leave chat  [Tab] Switch Pane  [q] Quit"
)

var (
	boldStyle   = lipgloss.NewStyle().Bold(true)
	selStyle    = lipgloss.NewStyle().Reverse(true)
	errStyle    = lipgloss.NewStyle().Foreground(lipgloss.Color("1"))
	dimStyle    = lipgloss.NewStyle().Foreground(lipgloss.Color("8"))
	paneBorder  = lipgloss.NewStyle().Border(lipgloss.RoundedBorder())
	focusBorder = paneBorder.BorderForeground(lipgloss.Color("6"))
)

// members is the display role and avatar colour of each roster agent. Agents not
// listed get no role and a neutral colour.
var members = map[string]struct{ role, color string }{
	"pm":    {"manager", "5"},
	"jon":   {"core", "4"},
	"lili":  {"TUI", "2"},
	"david": {"web", "3"},
}

// Run shows the feed until the user quits. The board is the starting view.
func Run(f *feed.Feed) error {
	ensureColour()
	_, err := tea.NewProgram(app{feed: f, boardMode: true}).Run()
	return err
}

type app struct {
	feed      *feed.Feed
	tasks     []*model.Task
	sel       int
	err       error
	boardMode bool
	chatFocus bool // board only: up/down scroll the conversation, not the selection
	chatBack  int  // messages scrolled back from the newest
	agents    []status.Line
	width     int
	height    int
}

type pollMsg struct {
	tasks  []*model.Task
	agents []status.Line
	err    error
}

// poll runs the feed once. Only one poll is in flight at a time: the next one
// is scheduled from Update when this result arrives.
func poll(f *feed.Feed) tea.Msg {
	tasks, err := f.Poll()
	agents := status.Lines(time.Now(), f.Sessions(), f.Heartbeats())
	return pollMsg{tasks: tasks, agents: agents, err: err}
}

func (a app) Init() tea.Cmd {
	f := a.feed
	return func() tea.Msg { return poll(f) }
}

func (a app) pollLater() tea.Cmd {
	f := a.feed
	return tea.Tick(pollEvery, func(time.Time) tea.Msg { return poll(f) })
}

func (a app) Update(msg tea.Msg) (tea.Model, tea.Cmd) {
	switch msg := msg.(type) {
	case tea.WindowSizeMsg:
		a.width, a.height = msg.Width, msg.Height
	case pollMsg:
		a.tasks, a.agents, a.err = msg.tasks, msg.agents, msg.err
		a.sel = clamp(a.sel, len(a.tasks))
		return a, a.pollLater()
	case tea.KeyPressMsg:
		key := msg.String()
		switch {
		case key == "q" || key == "ctrl+c":
			return a, tea.Quit
		case key == "tab":
			a.boardMode = !a.boardMode
			a.chatFocus = false
		case a.boardMode && key == "c":
			a.chatFocus = !a.chatFocus
		case a.boardMode && key == "esc":
			a.chatFocus = false
		case a.boardMode && a.chatFocus && (key == "up" || key == "k"):
			a = a.scroll(1)
		case a.boardMode && a.chatFocus && (key == "down" || key == "j"):
			a = a.scroll(-1)
		case key == "up" || key == "k":
			a = a.move(0, -1)
		case key == "down" || key == "j":
			a = a.move(0, 1)
		case key == "left" || key == "h":
			a = a.move(-1, 0)
		case key == "right" || key == "l":
			a = a.move(1, 0)
		}
	}
	return a, nil
}

func clamp(i, n int) int {
	switch {
	case n == 0 || i < 0:
		return 0
	case i >= n:
		return n - 1
	}
	return i
}

// altScreen is a full-screen view of content with the pictures drawn over it.
func altScreen(content string, imgs []tea.Image) tea.View {
	v := tea.NewView(content)
	v.AltScreen = true
	v.Images = imgs
	return v
}

// View renders the screen. The board draws the agent pictures over blank cells.
func (a app) View() tea.View {
	if a.width == 0 {
		return altScreen("", nil)
	}
	if a.boardMode {
		return altScreen(a.boardView())
	}
	leftW := min(maxList, a.width/3)
	rightW := a.width - leftW
	bodyH := max(a.height-1, 3) // last line is the status
	innerH := bodyH - 2         // minus the border

	left := pane(a.list(leftW-2, innerH), leftW, bodyH)
	right := pane(a.detail(rightW-2, innerH), rightW, bodyH)

	return altScreen(lipgloss.JoinHorizontal(lipgloss.Top, left, right)+"\n"+a.errLine(), nil)
}

// scroll moves the chat back (dir > 0, older messages) or forward (dir < 0)
// within the selected task's messages.
func (a app) scroll(dir int) app {
	if len(a.tasks) == 0 {
		return a
	}
	last := max(len(a.tasks[a.sel].Conversation)-1, 0)
	a.chatBack = min(max(a.chatBack+dir, 0), last)
	return a
}

// move shifts the selection. In the list view only rows move. On the board,
// rows move within the lane and columns skip empty lanes. A new selection
// shows the newest messages again.
func (a app) move(dc, dr int) app {
	if !a.boardMode {
		if dr != 0 {
			a.sel = clamp(a.sel+dr, len(a.tasks))
		}
		return a
	}
	cols := board.Columns(a.tasks)
	c, r := a.boardPos(cols)
	if c < 0 {
		return a
	}
	if dc != 0 {
		for next := c + dc; next >= 0 && next < len(cols); next += dc {
			if n := len(cols[next].Tasks); n > 0 {
				c, r = next, min(r, n-1)
				break
			}
		}
	}
	if dr != 0 {
		r = clamp(r+dr, len(cols[c].Tasks))
	}
	if a.sel != cols[c].Tasks[r] {
		a.chatBack = 0
	}
	a.sel = cols[c].Tasks[r]
	return a
}

// boardPos returns the lane and row of the selected task, or -1, -1 if the
// selection is in no lane.
func (a app) boardPos(cols []board.Column) (int, int) {
	for c, col := range cols {
		for r, i := range col.Tasks {
			if i == a.sel {
				return c, r
			}
		}
	}
	return -1, -1
}

// boardView draws the top bar, the kanban row, the three panes, the error line
// when there is one, and the key hints. It also returns the agent pictures.
func (a app) boardView() (string, []tea.Image) {
	stacked := a.width < stackBelow
	kanbanH := max(a.height/5, 5)
	if stacked {
		kanbanH = 1
	}
	errH := 0
	if a.err != nil {
		errH = 1
	}
	bodyH := max(a.height-kanbanH-2-errH, 6) // top bar and hints take two lines
	top := 1 + kanbanH                       // the top bar is one line
	kanban, kimgs := a.kanban(1, kanbanH)
	body, bimgs := a.body(top, bodyH)
	parts := []string{a.topBar(), kanban, body}
	if a.err != nil {
		parts = append(parts, a.errLine())
	}
	hints := hintsBoard
	if a.chatFocus {
		hints = hintsChat
	}
	return strings.Join(append(parts, clip(hints, a.width)), "\n"), append(kimgs, bimgs...)
}

// topBar is the counts of roster agents and tasks, the log links, the session
// name (the work log file name without extension) and the current time.
func (a app) topBar() string {
	p := a.feed.WorklogPath()
	session := strings.TrimSuffix(filepath.Base(p), filepath.Ext(p))
	left := boldStyle.Render(fmt.Sprintf("AGENTS [%d]", len(a.agents))) + " * " +
		boldStyle.Render(fmt.Sprintf("TASKS [%d]", len(a.tasks))) + " * LOGS * CONFIG"
	return clip(left+"  "+session+"  "+time.Now().Format("15:04:05"), a.width)
}

// kanban draws one pane per lane, h lines tall. In a stacked layout (h == 1)
// it is one line of lane counts.
func (a app) kanban(y0, h int) (string, []tea.Image) {
	cols := board.Columns(a.tasks)
	if h == 1 {
		parts := make([]string, 0, len(cols))
		for _, col := range cols {
			parts = append(parts, fmt.Sprintf("%s (%d)", laneLabel(col.Name), len(col.Tasks)))
		}
		return clip(strings.Join(parts, " · "), a.width), nil
	}
	selC, selR := a.boardPos(cols)

	laneW := max(a.width/len(cols), 4)
	panes := make([]string, 0, len(cols))
	var imgs []tea.Image
	x := 0
	for c, col := range cols {
		w := laneW
		if c == len(cols)-1 {
			w = a.width - laneW*(len(cols)-1)
		}
		row := -1
		if c == selC {
			row = selR
		}
		header := boldStyle.Render(fmt.Sprintf("%s (%d)", laneLabel(col.Name), len(col.Tasks)))
		cards, owners := a.cards(col, row, w-2, h-3)
		panes = append(panes, pane(append([]string{header}, cards...), w, h))
		slots := make([]avatarSlot, 0, len(owners))
		for i, o := range owners {
			slots = append(slots, avatarSlot{agent: o, x: 0, y: 1 + i, cols: miniAvatarCols, rows: miniAvatarRows})
		}
		imgs = append(imgs, placeAvatars(slots, x, y0, w, h)...)
		x += w
	}
	return lipgloss.JoinHorizontal(lipgloss.Top, panes...), imgs
}

// body draws the agents, conversation and task panes in h lines, starting at
// line top: side by side, or stacked when the terminal is narrow. It also
// returns the agent and conversation pictures.
func (a app) body(top, h int) (string, []tea.Image) {
	agentW, agentsH := a.agentsPane(h)
	agentSlots := make([]avatarSlot, 0, len(a.agents))
	for k := range a.agents {
		agentSlots = append(agentSlots, avatarSlot{agent: a.agents[k].Agent, y: 3 * k, cols: avatarCols, rows: avatarRows})
	}
	if a.width < stackBelow {
		// The conversation keeps at least 10 lines; agents and task yield first.
		taskH := min(9, h/4)
		chatH := h - agentsH - taskH
		chat, chatSlots := a.chatPane(a.width, chatH)
		out := lipgloss.JoinVertical(lipgloss.Left,
			pane(a.agentRows(a.width-2, agentsH-2), a.width, agentsH),
			chat,
			pane(a.taskRows(a.width-2, taskH-2), a.width, taskH))
		imgs := placeAvatars(agentSlots, 0, top, a.width, agentsH)
		return out, append(imgs, placeAvatars(chatSlots, 0, top+agentsH, a.width, chatH)...)
	}
	rightW := min(taskW, a.width/3)
	midW := a.width - agentW - rightW
	chat, chatSlots := a.chatPane(midW, h)
	out := lipgloss.JoinHorizontal(lipgloss.Top,
		pane(a.agentRows(agentW-2, agentsH-2), agentW, agentsH),
		chat,
		pane(a.taskRows(rightW-2, h-2), rightW, h))
	imgs := placeAvatars(agentSlots, 0, top, agentW, agentsH)
	return out, append(imgs, placeAvatars(chatSlots, agentW, top, midW, h)...)
}

// agentsPane is the width and height of the agents pane in a board body h lines
// tall. Stacked, it takes its rows and at most 40% of the body.
func (a app) agentsPane(h int) (int, int) {
	if a.width < stackBelow {
		return a.width, min(3*len(a.agents)+2, h*4/10)
	}
	return min(agentsW, a.width/3), h
}

// agentRows is one 3-line card per roster agent: avatar, name and role, the
// state badge, and the agent's current task. The card of the selected task's
// owner is marked.
func (a app) agentRows(w, room int) []string {
	owner := ""
	if len(a.tasks) > 0 {
		owner = a.tasks[a.sel].Owner
	}
	rows := make([]string, 0, 3*len(a.agents))
	pad := strings.Repeat(" ", avatarCols+1) // the picture's cells, then a space
	for _, l := range a.agents {
		head := boldStyle.Render(l.Agent) + " " + dimStyle.Render(members[l.Agent].role)
		if l.Agent == owner {
			head += " " + errStyle.Render("<-- SELECTED")
		}
		rows = append(rows,
			clip(pad+head, w),
			clip(pad+badge(l.State), w),
			clip(pad+"↳ Task: "+a.taskTitle(l.Agent), w))
	}
	return fit(rows, room)
}

// taskTitle is the title of the agent's current task, or "no task".
func (a app) taskTitle(agent string) string {
	if t := a.currentTask(agent); t != nil {
		return t.Title
	}
	return "no task"
}

// badge is the agent's state in capitals, "[* WORKING]" style: green when
// working, amber when waiting, grey otherwise.
func badge(s status.State) string {
	label := "[* " + strings.ToUpper(string(s)) + "]"
	switch s {
	case status.Working:
		return lipgloss.NewStyle().Foreground(lipgloss.Color("2")).Render(label)
	case status.Waiting:
		return lipgloss.NewStyle().Foreground(lipgloss.Color("3")).Render(label)
	}
	return dimStyle.Render(label)
}

// currentTask returns the agent's most recently touched task that is not done,
// or nil.
func (a app) currentTask(agent string) *model.Task {
	var cur *model.Task
	var curT time.Time
	for _, t := range a.tasks {
		if t.Owner != agent || t.State == worklog.Done || len(t.Events) == 0 {
			continue
		}
		last := t.Events[len(t.Events)-1].Time
		if cur == nil || !last.Before(curT) {
			cur, curT = t, last
		}
	}
	return cur
}

// chatPane is the selected task's conversation in a bordered pane, w x h: the
// title, the bubbles, and a disabled input line. The border is highlighted
// while the chat has focus.
func (a app) chatPane(w, h int) (string, []avatarSlot) {
	style := paneBorder
	if a.chatFocus {
		style = focusBorder
	}
	bubbles, slots := a.chatRows(w-2, h-4)
	rows := append([]string{a.chatHeader(w - 2)}, bubbles...)
	for i := range slots {
		slots[i].y++ // the header line
	}
	rows = append(rows, dimStyle.Render(clip("Send message to active group...", w-2)))
	return paneWith(style, rows, w, h), slots
}

// chatHeader is the conversation title, "CONVERSATION: <owner> <-> team", and
// how far back the chat is scrolled.
func (a app) chatHeader(w int) string {
	if len(a.tasks) == 0 {
		return boldStyle.Render("CONVERSATION")
	}
	t := a.tasks[a.sel]
	s := boldStyle.Render("CONVERSATION: "+ownerOf(t)) + " <-> team"
	if a.chatBack > 0 {
		s += dimStyle.Render(fmt.Sprintf("  scrolled back %d", a.chatBack))
	}
	return clip(s, w)
}

// chatRows returns bubbles that fit in room lines, newest at the bottom, and
// the pictures of their senders. The newest chatBack messages are left out.
func (a app) chatRows(w, room int) ([]string, []avatarSlot) {
	room = max(room, 0)
	if len(a.tasks) == 0 {
		return []string{"no tasks yet"}, nil
	}
	t := a.tasks[a.sel]
	if len(t.Conversation) == 0 {
		return []string{"no messages"}, nil
	}
	end := max(len(t.Conversation)-a.chatBack, 1)
	bw := max(w*3/4, 16)
	type block struct {
		text   string
		lines  int
		sender string
		own    bool
	}
	var blocks []block
	used := 0
	for i := end - 1; i >= 0; i-- {
		r := t.Conversation[i]
		sender, own := senderOf(ownerOf(t), r)
		b := bubble(ownerOf(t), r, w, bw)
		n := strings.Count(b, "\n") + 1
		if used+n > room {
			// A bubble taller than the pane shows its first lines, so the sender
			// and time stay visible.
			if len(blocks) == 0 && room > 0 {
				text := strings.Join(strings.Split(b, "\n")[:room], "\n")
				blocks = append(blocks, block{text, room, sender, own})
				used = room
			}
			break
		}
		blocks = append(blocks, block{b, n, sender, own})
		used += n
	}
	rows := make([]string, 0, room)
	for i := used; i < room; i++ {
		rows = append(rows, "")
	}
	var slots []avatarSlot
	y := len(rows)
	for i := len(blocks) - 1; i >= 0; i-- {
		bl := blocks[i]
		if _, ok := avatarPics[bl.sender]; ok {
			x := 0
			if bl.own {
				x = w - miniAvatarCols
			}
			slots = append(slots, avatarSlot{agent: bl.sender, x: x, y: y, cols: miniAvatarCols, rows: miniAvatarRows})
		}
		rows = append(rows, bl.text)
		y += bl.lines
	}
	return rows, slots
}

// bubble is one message: a sender and time line, then the text in a bordered
// box. The owner's messages sit on the right, everything else on the left. The
// box is bw columns wide, in a w-wide row.
func bubble(owner string, r sessions.Record, w, bw int) string {
	sender, own := senderOf(owner, r)
	color := senderColor(sender)
	head := lipgloss.NewStyle().Bold(true).Foreground(lipgloss.Color(color)).Render(sender) + "  " + dimStyle.Render(stamp(r.Time))
	body := oneLine(preview(r.Text), 0)
	if body == "" {
		body = dimStyle.Render("(no text)")
	}
	pos := lipgloss.Left
	if own {
		pos = lipgloss.Right
	}
	headLine := lipgloss.PlaceHorizontal(w, pos, head)
	if _, ok := avatarPics[sender]; ok {
		// The head keeps clear of the sender's picture on its side of the line.
		const side = miniAvatarCols + 1
		if own {
			headLine = lipgloss.PlaceHorizontal(w-side, lipgloss.Right, head) + strings.Repeat(" ", side)
		} else {
			headLine = strings.Repeat(" ", side) + lipgloss.PlaceHorizontal(w-side, lipgloss.Left, head)
		}
	}
	return headLine + "\n" +
		lipgloss.PlaceHorizontal(w, pos, bubbleBox(color).Width(bw-2).Render(body))
}

// senderColor is the colour of a sender's name and bubble border: the member's
// colour, or grey for anyone not on the roster.
func senderColor(sender string) string {
	if c := members[sender].color; c != "" {
		return c
	}
	return "8"
}

// bubbleBox is the bordered box of a message in colour c.
func bubbleBox(c string) lipgloss.Style {
	return lipgloss.NewStyle().Border(lipgloss.RoundedBorder()).BorderForeground(lipgloss.Color(c)).Padding(0, 1)
}

// senderOf names the sender of a transcript record and reports whether it is
// the owner's own message.
func senderOf(owner string, r sessions.Record) (string, bool) {
	switch r.Role {
	case "assistant":
		return owner, true
	case "user":
		return "user", false
	case "irc:incoming":
		return "irc", false
	case "toolResult":
		return "tool", false
	}
	return r.Role, false
}

// taskRows is the selected task from worklog data: title, id, owner, state,
// assigned/started/done times, and the blocked note in red.
func (a app) taskRows(w, room int) []string {
	if len(a.tasks) == 0 {
		return []string{"no tasks yet"}
	}
	t := a.tasks[a.sel]
	rows := []string{
		boldStyle.Render("CURRENT TASK: " + t.ID),
		t.Title,
		"owner     " + ownerOf(t),
		"state     " + stateLabel(t.State),
		"assigned  " + stampOf(t, worklog.Assigned),
		"started   " + stampOf(t, worklog.Started),
		"done      " + stampOf(t, worklog.Done),
	}
	if t.State == worklog.Blocked {
		rows = append(rows, errStyle.Render("blocked: "+blockedNote(t)))
	}
	for i := range rows {
		rows[i] = clip(rows[i], w)
	}
	return fit(rows, room)
}

// stampOf is the time of the task's latest event of kind, or "-".
func stampOf(t *model.Task, kind string) string {
	var at time.Time
	for _, ev := range t.Events {
		if ev.Event == kind {
			at = ev.Time
		}
	}
	if at.IsZero() {
		return "-"
	}
	return stamp(at)
}

// blockedNote is the note of the task's latest blocked event, or "".
func blockedNote(t *model.Task) string {
	for i := len(t.Events) - 1; i >= 0; i-- {
		if t.Events[i].Event == worklog.Blocked {
			return t.Events[i].Note
		}
	}
	return ""
}

// cards returns the lane's task rows and their owners, windowed so the row sel
// (an index into the lane, -1 for none) stays visible. Each row leaves room at
// its left for the owner's picture.
func (a app) cards(col board.Column, sel, w, h int) ([]string, []string) {
	if h <= 0 {
		return nil, nil
	}
	start := 0
	if sel >= h {
		start = sel - h + 1
	}
	end := min(start+h, len(col.Tasks))
	rows := make([]string, 0, end-start)
	owners := make([]string, 0, end-start)
	pad := strings.Repeat(" ", miniAvatarCols+1) // the picture's cells, then a space
	for i := start; i < end; i++ {
		t := a.tasks[col.Tasks[i]]
		row := clip(fmt.Sprintf("%s %s %s", t.ID, ownerOf(t), t.Title), w-len(pad))
		if i == sel {
			row = selStyle.Render(row)
		}
		rows = append(rows, pad+row)
		owners = append(owners, t.Owner)
	}
	return rows, owners
}

// errLine is the status line: the last poll error, if any.
func (a app) errLine() string {
	if a.err == nil {
		return ""
	}
	return errStyle.Render("error: " + oneLine(a.err.Error(), a.width))
}

// list returns the task rows, windowed so the selected row stays visible.
func (a app) list(w, h int) []string {
	if len(a.tasks) == 0 {
		return []string{"no tasks yet"}
	}
	start := 0
	if a.sel >= h {
		start = a.sel - h + 1
	}
	end := min(start+h, len(a.tasks))
	rows := make([]string, 0, end-start)
	for i := start; i < end; i++ {
		t := a.tasks[i]
		row := clip(fmt.Sprintf("%s %-11s %s", t.ID, stateLabel(t.State), ownerOf(t)), w)
		if i == a.sel {
			row = selStyle.Render(row)
		}
		rows = append(rows, row)
	}
	return rows
}

// detail returns the last h lines of the selected task: header, events, then
// the newest conversation messages that fit.
func (a app) detail(w, h int) []string {
	if len(a.tasks) == 0 {
		return nil
	}
	t := a.tasks[a.sel]
	var lines []string
	add := func(s string) { lines = append(lines, clip(s, w)) }

	add(boldStyle.Render(t.ID + "  " + t.Title))
	add(fmt.Sprintf("state %s   owner %s", stateLabel(t.State), ownerOf(t)))
	if t.Session != "" {
		add("session " + t.Session)
	} else {
		add("conversation none")
	}
	add("")
	add(boldStyle.Render("events"))
	for _, ev := range t.Events {
		add(fmt.Sprintf("  %s  %-9s %s  %s", stamp(ev.Time), ev.Event, ev.Agent, oneLine(ev.Note, 0)))
	}
	add("")
	add(boldStyle.Render(fmt.Sprintf("conversation (%d)", len(t.Conversation))))

	lines = append(lines, tailConvo(t.Conversation, w, max(h-len(lines), 0))...)
	if len(lines) > h {
		lines = lines[len(lines)-h:]
	}
	return lines
}

// tailConvo returns the newest messages that fit in room lines, oldest first.
func tailConvo(recs []sessions.Record, w, room int) []string {
	var tail []string
	for i := len(recs) - 1; i >= 0 && len(tail) < room; i-- {
		tail = append(tail, convoLine(recs[i], w))
	}
	for i, j := 0, len(tail)-1; i < j; i, j = i+1, j-1 {
		tail[i], tail[j] = tail[j], tail[i]
	}
	return tail
}

func ownerOf(t *model.Task) string {
	if t.Owner == "" {
		return "-"
	}
	return t.Owner
}

func convoLine(r sessions.Record, w int) string {
	return clip(fmt.Sprintf("  %s  %-13s %s", stamp(r.Time), r.Role, oneLine(preview(r.Text), 0)), w)
}

// fit truncates rows to n lines.
func fit(rows []string, n int) []string {
	if len(rows) > n {
		return rows[:max(n, 0)]
	}
	return rows
}

// pane draws rows inside a border of total size w x h.
func pane(rows []string, w, h int) string {
	return paneWith(paneBorder, rows, w, h)
}

func paneWith(style lipgloss.Style, rows []string, w, h int) string {
	return style.Width(w - 2).Height(h - 2).MaxWidth(w).MaxHeight(h).Render(strings.Join(rows, "\n"))
}

// laneLabel is the kanban header of a lane.
func laneLabel(lane string) string {
	switch lane {
	case worklog.Assigned:
		return "Assigned"
	case worklog.Started:
		return "In progress"
	case worklog.Blocked:
		return "Blocked"
	case worklog.Done:
		return "Done"
	}
	return lane
}

func stateLabel(state string) string {
	switch state {
	case worklog.Assigned:
		return "pending"
	case worklog.Started:
		return "in progress"
	case worklog.Done:
		return "done"
	case worklog.Blocked:
		return "blocked"
	}
	return state
}

func stamp(t time.Time) string {
	if t.IsZero() {
		return "--:--:--"
	}
	return t.Local().Format("01-02 15:04:05")
}

// clip truncates s to w display columns. A non-positive w leaves s as is.
func clip(s string, w int) string {
	if w <= 0 {
		return s
	}
	return lipgloss.NewStyle().MaxWidth(w).Render(s)
}

// oneLine collapses runs of whitespace. A positive max truncates the result.
func oneLine(s string, max int) string {
	f := strings.Join(strings.Fields(s), " ")
	if max > 0 && utf8.RuneCountInString(f) > max {
		return string([]rune(f)[:max]) + "…"
	}
	return f
}

// preview returns the start of a message, cut on a rune boundary.
func preview(s string) string {
	if len(s) <= previewB {
		return s
	}
	i := previewB
	for i > 0 && !utf8.RuneStart(s[i]) {
		i--
	}
	return s[:i]
}
