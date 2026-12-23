// Package tui shows the team state in two modes. The list view has the task
// list on the left and the selected task's events and owner conversation on the
// right. The board view has a top bar, a kanban row of state lanes, and three
// panes below: the agents roster, the selected task's conversation and the
// selected task. Terminals narrower than stackBelow stack the three panes. It
// polls the feed, so new log lines and transcript messages appear without a
// restart.
package tui

import (
	"fmt"
	"strings"
	"time"
	"unicode/utf8"

	tea "github.com/charmbracelet/bubbletea"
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
	maxList    = 40  // left pane width cap, columns
	previewB   = 512 // bytes of a message shown per conversation line
	stackBelow = 100 // board panes stack vertically narrower than this, columns
)

var (
	boldStyle  = lipgloss.NewStyle().Bold(true)
	selStyle   = lipgloss.NewStyle().Reverse(true)
	errStyle   = lipgloss.NewStyle().Foreground(lipgloss.Color("1"))
	paneBorder = lipgloss.NewStyle().Border(lipgloss.RoundedBorder())
)

// Run shows the feed until the user quits.
func Run(f *feed.Feed) error {
	_, err := tea.NewProgram(app{feed: f}, tea.WithAltScreen()).Run()
	return err
}

type app struct {
	feed      *feed.Feed
	tasks     []*model.Task
	sel       int
	err       error
	boardMode bool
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
	case tea.KeyMsg:
		switch msg.String() {
		case "q", "ctrl+c":
			return a, tea.Quit
		case "tab":
			a.boardMode = !a.boardMode
		case "up", "k":
			a = a.move(0, -1)
		case "down", "j":
			a = a.move(0, 1)
		case "left", "h":
			a = a.move(-1, 0)
		case "right", "l":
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

func (a app) View() string {
	if a.width == 0 {
		return ""
	}
	if a.boardMode {
		return a.boardView()
	}
	leftW := min(maxList, a.width/3)
	rightW := a.width - leftW
	bodyH := max(a.height-1, 3) // last line is the status
	innerH := bodyH - 2         // minus the border

	left := pane(a.list(leftW-2, innerH), leftW, bodyH)
	right := pane(a.detail(rightW-2, innerH), rightW, bodyH)

	return lipgloss.JoinHorizontal(lipgloss.Top, left, right) + "\n" + a.errLine()
}

// move shifts the selection. In the list view only rows move. On the board,
// rows move within the lane and columns skip empty lanes.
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
// when there is one, and the key hints.
func (a app) boardView() string {
	kanbanH := max(a.height*3/10, 6)
	bodyH := max(a.height-kanbanH-2, 6) // top bar and key hints
	parts := []string{a.topBar(), a.kanban(kanbanH), a.body(bodyH)}
	if a.err != nil {
		bodyH--
		parts[2] = a.body(bodyH)
		parts = append(parts, a.errLine())
	}
	parts = append(parts, clip("tab list/board · arrows or hjkl move · q quit", a.width))
	return strings.Join(parts, "\n")
}

// topBar is the team name, the task count of each lane and the work log path.
func (a app) topBar() string {
	cols := board.Columns(a.tasks)
	parts := make([]string, 0, len(cols))
	for _, col := range cols {
		parts = append(parts, fmt.Sprintf("%s %d", strings.ToLower(laneLabel(col.Name)), len(col.Tasks)))
	}
	return clip(boldStyle.Render("go-teams")+"  "+strings.Join(parts, " · ")+"  "+a.feed.WorklogPath(), a.width)
}

// kanban draws one pane per lane, h lines tall.
func (a app) kanban(h int) string {
	cols := board.Columns(a.tasks)
	selC, selR := a.boardPos(cols)

	laneW := max(a.width/len(cols), 4)
	panes := make([]string, 0, len(cols))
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
		rows := append([]string{header}, a.cards(col, row, w-2, h-3)...)
		panes = append(panes, pane(rows, w, h))
	}
	return lipgloss.JoinHorizontal(lipgloss.Top, panes...)
}

// body draws the agents, conversation and task panes in h lines: side by side,
// or stacked when the terminal is narrow.
func (a app) body(h int) string {
	if a.width < stackBelow {
		agentsH := 2*len(model.Roster) + 2
		taskH := 9
		convoH := max(h-agentsH-taskH, 4)
		return lipgloss.JoinVertical(lipgloss.Left,
			pane(a.agentRows(a.width-2), a.width, agentsH),
			pane(a.conversationRows(a.width-2, convoH-2), a.width, convoH),
			pane(a.taskRows(a.width-2), a.width, taskH))
	}
	leftW := max(a.width/4, 24)
	rightW := max(a.width/3, 30)
	midW := a.width - leftW - rightW
	return lipgloss.JoinHorizontal(lipgloss.Top,
		pane(a.agentRows(leftW-2), leftW, h),
		pane(a.conversationRows(midW-2, h-2), midW, h),
		pane(a.taskRows(rightW-2), rightW, h))
}

// agentRows lists each roster agent's state badge and current task.
func (a app) agentRows(w int) []string {
	rows := make([]string, 0, 2*len(a.agents))
	for _, l := range a.agents {
		rows = append(rows, clip(boldStyle.Render(l.Agent)+"  "+badge(l.State), w))
		task := "  no task"
		if t := a.currentTask(l.Agent); t != nil {
			task = "  " + t.ID + " " + t.Title
		}
		rows = append(rows, clip(task, w))
	}
	return rows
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

// conversationRows is the selected task's owner and its newest transcript
// messages, at most room lines.
func (a app) conversationRows(w, room int) []string {
	if len(a.tasks) == 0 {
		return []string{"no tasks yet"}
	}
	t := a.tasks[a.sel]
	rows := []string{boldStyle.Render("CONVERSATION"), clip(t.ID+"  owner "+ownerOf(t), w)}
	if len(t.Conversation) == 0 {
		return append(rows, "no messages")
	}
	return append(rows, tailConvo(t.Conversation, w, room-len(rows))...)
}

// taskRows is the selected task's title, owner, state, timestamps and, when
// blocked, the note of its latest blocked event.
func (a app) taskRows(w int) []string {
	if len(a.tasks) == 0 {
		return []string{"no tasks yet"}
	}
	t := a.tasks[a.sel]
	rows := []string{boldStyle.Render(t.ID + "  " + t.Title), "owner " + ownerOf(t), "state " + stateLabel(t.State)}
	if n := len(t.Events); n > 0 {
		rows = append(rows, "first event "+stamp(t.Events[0].Time), "latest event "+stamp(t.Events[n-1].Time))
	}
	if t.State == worklog.Blocked {
		if note := blockedNote(t); note != "" {
			rows = append(rows, "blocked: "+note)
		}
	}
	for i := range rows {
		rows[i] = clip(rows[i], w)
	}
	return rows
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

func badge(s status.State) string {
	return "[" + string(s) + "]"
}

// cards returns the lane's task rows, windowed so the row sel (an index into
// the lane, -1 for none) stays visible.
func (a app) cards(col board.Column, sel, w, h int) []string {
	if h <= 0 {
		return nil
	}
	start := 0
	if sel >= h {
		start = sel - h + 1
	}
	end := min(start+h, len(col.Tasks))
	rows := make([]string, 0, end-start)
	for i := start; i < end; i++ {
		t := a.tasks[col.Tasks[i]]
		row := clip(fmt.Sprintf("%s %s %s", t.ID, ownerOf(t), t.Title), w)
		if i == sel {
			row = selStyle.Render(row)
		}
		rows = append(rows, row)
	}
	return rows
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

// pane draws rows inside a border of total size w x h.
func pane(rows []string, w, h int) string {
	return paneBorder.Width(w - 2).Height(h - 2).Render(strings.Join(rows, "\n"))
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
