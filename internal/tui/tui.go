// Package tui shows the team state: the task list on the left, and the selected
// task's events and owner conversation on the right. It polls the feed, so new
// log lines and transcript messages appear without a restart.
package tui

import (
	"fmt"
	"strings"
	"time"
	"unicode/utf8"

	tea "github.com/charmbracelet/bubbletea"
	"github.com/charmbracelet/lipgloss"

	"go-teams/internal/feed"
	"go-teams/internal/model"
	"go-teams/internal/sessions"
	"go-teams/internal/worklog"
)

const (
	pollEvery = 500 * time.Millisecond
	maxList   = 40  // left pane width cap, columns
	previewB  = 512 // bytes of a message shown per conversation line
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
	feed   *feed.Feed
	tasks  []*model.Task
	sel    int
	err    error
	width  int
	height int
}

type pollMsg struct {
	tasks []*model.Task
	err   error
}

// poll runs the feed once. Only one poll is in flight at a time: the next one
// is scheduled from Update when this result arrives.
func poll(f *feed.Feed) tea.Msg {
	tasks, err := f.Poll()
	return pollMsg{tasks: tasks, err: err}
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
		a.tasks, a.err = msg.tasks, msg.err
		a.sel = clamp(a.sel, len(a.tasks))
		return a, a.pollLater()
	case tea.KeyMsg:
		switch msg.String() {
		case "q", "ctrl+c":
			return a, tea.Quit
		case "up", "k":
			a.sel = clamp(a.sel-1, len(a.tasks))
		case "down", "j":
			a.sel = clamp(a.sel+1, len(a.tasks))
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
	leftW := min(maxList, a.width/3)
	rightW := a.width - leftW
	bodyH := max(a.height-1, 3) // last line is the status
	innerH := bodyH - 2         // minus the border

	left := pane(a.list(leftW-2, innerH), leftW, bodyH)
	right := pane(a.detail(rightW-2, innerH), rightW, bodyH)

	status := ""
	if a.err != nil {
		status = errStyle.Render("error: " + oneLine(a.err.Error(), a.width))
	}
	return lipgloss.JoinHorizontal(lipgloss.Top, left, right) + "\n" + status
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

	// Format from the newest message back until the screen is full.
	room := max(h-len(lines), 0)
	var tail []string
	for i := len(t.Conversation) - 1; i >= 0 && len(tail) < room; i-- {
		tail = append(tail, convoLine(t.Conversation[i], w))
	}
	for i, j := 0, len(tail)-1; i < j; i, j = i+1, j-1 {
		tail[i], tail[j] = tail[j], tail[i]
	}
	lines = append(lines, tail...)
	if len(lines) > h {
		lines = lines[len(lines)-h:]
	}
	return lines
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
