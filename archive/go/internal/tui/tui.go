// Package tui shows the running omp sessions in two modes. The board view is the
// default: a top bar, a kanban row of state lanes, then three panes: agents, the
// selected session's conversation as chat, and the selected session's details.
// The list view has the session list on the left and the selected session's
// details and conversation on the right. Tab switches between them. Terminals
// narrower than stackBelow stack the board panes. The feed is polled, so
// sessions appear and exit, and new transcript messages appear, without a
// restart.
package tui

import (
	"fmt"
	"hash/fnv"
	"os"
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
)

const (
	pollEvery  = 500 * time.Millisecond
	maxList    = 40  // list view left pane width cap, columns
	previewB   = 512 // bytes of a message shown per conversation line
	stackBelow = 100 // board panes stack vertically narrower than this, columns
	agentsW    = 40  // board agents pane width cap, columns
	sessionW   = 36  // board session details pane width cap, columns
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

// nameColours are the colours a sender's name and bubble border take. A name
// keeps its colour across runs.
var nameColours = []string{"2", "3", "4", "5", "6", "1", "9", "10", "11", "12", "13", "14"}

// Run shows the feed until the user quits. The board is the starting view.
func Run(f *feed.Feed) error {
	ensureColour()
	var opts []tea.ProgramOption
	if useKitty() {
		opts = append(opts, tea.WithImageProtocol(tea.ImageProtocolKitty))
	}
	_, err := tea.NewProgram(app{feed: f, boardMode: true}, opts...).Run()
	return err
}

// useKitty reports whether the Kitty graphics protocol is forced. GO_TEAMS_IMAGES=kitty
// forces it; use it only as a last resort. Otherwise Kitty is forced when the host is
// kitty or Ghostty, told by TERM, TERM_PROGRAM, LC_TERMINAL, or the window variables
// kitty and Ghostty set in every shell (KITTY_WINDOW_ID, GHOSTTY_RESOURCES_DIR). The
// window variables survive a TERM override, as in ssh sessions. Bubble Tea's
// auto-detection draws half blocks when the Kitty query goes unanswered, as in TUIOS
// panes. TUIOS panes inherit TERM_PROGRAM from the host terminal. Inside tmux or GNU
// screen the outer terminal isn't the one we talk to, so detection stays automatic.
func useKitty() bool {
	if os.Getenv("GO_TEAMS_IMAGES") == "kitty" {
		return true
	}
	if os.Getenv("TMUX") != "" || os.Getenv("STY") != "" {
		return false
	}
	if os.Getenv("KITTY_WINDOW_ID") != "" || os.Getenv("GHOSTTY_RESOURCES_DIR") != "" {
		return true
	}
	name := strings.ToLower(os.Getenv("TERM") + " " + os.Getenv("TERM_PROGRAM") + " " + os.Getenv("LC_TERMINAL"))
	return strings.Contains(name, "kitty") || strings.Contains(name, "ghostty")
}

type app struct {
	feed      *feed.Feed
	agents    []model.Agent
	sel       int
	err       error
	boardMode bool
	chatFocus bool // board only: up/down scroll the conversation, not the selection
	chatBack  int  // messages scrolled back from the newest
	width     int
	height    int
	gen       int // incremented on every resize; see placeAvatars
}

type pollMsg struct {
	agents []model.Agent
	err    error
}

// poll runs the feed once. Only one poll is in flight at a time: the next one
// is scheduled from Update when this result arrives.
func poll(f *feed.Feed) tea.Msg {
	err := f.Poll()
	return pollMsg{agents: model.Fold(f.Live(), time.Now()), err: err}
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
		a.gen++
	case pollMsg:
		a.agents, a.err = msg.agents, msg.err
		a.sel = clamp(a.sel, len(a.agents))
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
// within the selected session's messages.
func (a app) scroll(dir int) app {
	if len(a.agents) == 0 {
		return a
	}
	last := max(len(a.agents[a.sel].Session.Records)-1, 0)
	a.chatBack = min(max(a.chatBack+dir, 0), last)
	return a
}

// move shifts the selection. In the list view only rows move. On the board,
// rows move within the lane and columns skip empty lanes. A new selection
// shows the newest messages again.
func (a app) move(dc, dr int) app {
	if !a.boardMode {
		if dr != 0 {
			a.sel = clamp(a.sel+dr, len(a.agents))
		}
		return a
	}
	cols := board.Columns(a.agents)
	c, r := a.boardPos(cols)
	if c < 0 {
		return a
	}
	if dc != 0 {
		for next := c + dc; next >= 0 && next < len(cols); next += dc {
			if n := len(cols[next].Agents); n > 0 {
				c, r = next, min(r, n-1)
				break
			}
		}
	}
	if dr != 0 {
		r = clamp(r+dr, len(cols[c].Agents))
	}
	if a.sel != cols[c].Agents[r] {
		a.chatBack = 0
	}
	a.sel = cols[c].Agents[r]
	return a
}

// boardPos returns the lane and row of the selected session, or -1, -1 if the
// selection is in no lane.
func (a app) boardPos(cols []board.Column) (int, int) {
	for c, col := range cols {
		for r, i := range col.Agents {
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

// topBar is the count of running sessions and the current time.
func (a app) topBar() string {
	left := boldStyle.Render(fmt.Sprintf("AGENTS [%d]", len(a.agents)))
	return clip(left+"  "+time.Now().Format("15:04:05"), a.width)
}

// kanban draws one pane per lane, h lines tall. In a stacked layout (h == 1)
// it is one line of lane counts.
func (a app) kanban(y0, h int) (string, []tea.Image) {
	cols := board.Columns(a.agents)
	if h == 1 {
		parts := make([]string, 0, len(cols))
		for _, col := range cols {
			parts = append(parts, fmt.Sprintf("%s (%d)", laneLabel(col.Name), len(col.Agents)))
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
		header := boldStyle.Render(fmt.Sprintf("%s (%d)", laneLabel(col.Name), len(col.Agents)))
		cards, dirs := a.cards(col, row, w-2, h-3)
		panes = append(panes, pane(append([]string{header}, cards...), w, h))
		slots := make([]avatarSlot, 0, len(dirs))
		for i, d := range dirs {
			slots = append(slots, avatarSlot{name: d, x: 0, y: 1 + i, cols: miniAvatarCols, rows: miniAvatarRows})
		}
		imgs = append(imgs, placeAvatars(slots, x, y0, w, h, a.gen)...)
		x += w
	}
	return lipgloss.JoinHorizontal(lipgloss.Top, panes...), imgs
}

// body draws the agents, conversation and session panes in h lines, starting at
// line top: side by side, or stacked when the terminal is narrow. It also
// returns the agent and conversation pictures.
func (a app) body(top, h int) (string, []tea.Image) {
	agentW, agentsH := a.agentsPane(h)
	agentSlots := make([]avatarSlot, 0, len(a.agents))
	for k := range a.agents {
		agentSlots = append(agentSlots, avatarSlot{name: a.agents[k].Dir(), y: 3 * k, cols: avatarCols, rows: avatarRows})
	}
	if a.width < stackBelow {
		// The conversation keeps at least 10 lines; agents and session yield first.
		sessH := min(9, h/4)
		chatH := h - agentsH - sessH
		chat, chatSlots := a.chatPane(a.width, chatH)
		out := lipgloss.JoinVertical(lipgloss.Left,
			pane(a.agentRows(a.width-2, agentsH-2), a.width, agentsH),
			chat,
			pane(a.sessionRows(a.width-2, sessH-2), a.width, sessH))
		imgs := placeAvatars(agentSlots, 0, top, a.width, agentsH, a.gen)
		return out, append(imgs, placeAvatars(chatSlots, 0, top+agentsH, a.width, chatH, a.gen)...)
	}
	rightW := min(sessionW, a.width/3)
	midW := a.width - agentW - rightW
	chat, chatSlots := a.chatPane(midW, h)
	out := lipgloss.JoinHorizontal(lipgloss.Top,
		pane(a.agentRows(agentW-2, agentsH-2), agentW, agentsH),
		chat,
		pane(a.sessionRows(rightW-2, h-2), rightW, h))
	imgs := placeAvatars(agentSlots, 0, top, agentW, agentsH, a.gen)
	return out, append(imgs, placeAvatars(chatSlots, agentW, top, midW, h, a.gen)...)
}

// agentsPane is the width and height of the agents pane in a board body h lines
// tall. Stacked, it takes its rows and at most 40% of the body.
func (a app) agentsPane(h int) (int, int) {
	if a.width < stackBelow {
		return a.width, min(3*len(a.agents)+2, h*4/10)
	}
	return min(agentsW, a.width/3), h
}

// agentRows is one 3-line card per session: avatar and name, the state badge,
// and the newest message. The selected session's card is marked.
func (a app) agentRows(w, room int) []string {
	rows := make([]string, 0, 3*len(a.agents))
	pad := strings.Repeat(" ", avatarCols+1) // the picture's cells, then a space
	for i, ag := range a.agents {
		head := boldStyle.Render(ag.Name)
		if i == a.sel {
			head += " " + errStyle.Render("<-- SELECTED")
		}
		rows = append(rows,
			clip(pad+head, w),
			clip(pad+badge(ag.State), w),
			clip(pad+"↳ "+lastText(ag), w))
	}
	return fit(rows, room)
}

// lastText is the start of the session's newest message, or "no messages".
func lastText(ag model.Agent) string {
	recs := ag.Session.Records
	if len(recs) == 0 {
		return "no messages"
	}
	return oneLine(preview(recs[len(recs)-1].Text), 0)
}

// badge is the session's state in capitals, "[* WORKING]" style: green when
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

// chatPane is the selected session's conversation in a bordered pane, w x h: the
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

// chatHeader is the conversation title, "CONVERSATION: <name> <-> team", and
// how far back the chat is scrolled.
func (a app) chatHeader(w int) string {
	if len(a.agents) == 0 {
		return boldStyle.Render("CONVERSATION")
	}
	s := boldStyle.Render("CONVERSATION: "+a.agents[a.sel].Name) + " <-> team"
	if a.chatBack > 0 {
		s += dimStyle.Render(fmt.Sprintf("  scrolled back %d", a.chatBack))
	}
	return clip(s, w)
}

// chatRows returns bubbles that fit in room lines, newest at the bottom, and
// the pictures of their senders. The newest chatBack messages are left out.
func (a app) chatRows(w, room int) ([]string, []avatarSlot) {
	room = max(room, 0)
	if len(a.agents) == 0 {
		return []string{"no sessions yet"}, nil
	}
	ag := a.agents[a.sel]
	recs := ag.Session.Records
	if len(recs) == 0 {
		return []string{"no messages"}, nil
	}
	end := max(len(recs)-a.chatBack, 1)
	bw := max(w*3/4, 16)
	_, hasPic := avatarPics[ag.Dir()]
	type block struct {
		text  string
		lines int
		pic   bool
	}
	var blocks []block
	used := 0
	for i := end - 1; i >= 0; i-- {
		r := recs[i]
		_, own := senderOf(ag.Name, r)
		pic := own && hasPic
		b := bubble(ag.Name, r, w, bw, pic)
		n := strings.Count(b, "\n") + 1
		if used+n > room {
			// A bubble taller than the pane shows its first lines, so the sender
			// and time stay visible.
			if len(blocks) == 0 && room > 0 {
				text := strings.Join(strings.Split(b, "\n")[:room], "\n")
				blocks = append(blocks, block{text, room, pic})
				used = room
			}
			break
		}
		blocks = append(blocks, block{b, n, pic})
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
		if bl.pic {
			slots = append(slots, avatarSlot{name: ag.Dir(), x: w - miniAvatarCols, y: y, cols: miniAvatarCols, rows: miniAvatarRows})
		}
		rows = append(rows, bl.text)
		y += bl.lines
	}
	return rows, slots
}

// bubble is one message: a sender and time line, then the text in a bordered
// box. The agent's own messages sit on the right, everything else on the left.
// The box is bw columns wide, in a w-wide row. pic reserves the right of the
// head line for the agent's picture.
func bubble(name string, r sessions.Record, w, bw int, pic bool) string {
	sender, own := senderOf(name, r)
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
	if pic {
		const side = miniAvatarCols + 1
		headLine = lipgloss.PlaceHorizontal(w-side, lipgloss.Right, head) + strings.Repeat(" ", side)
	}
	return headLine + "\n" +
		lipgloss.PlaceHorizontal(w, pos, bubbleBox(color).Width(bw-2).Render(body))
}

// senderColor is the colour of a sender's name and bubble border. Agent names
// get a colour hashed from the name; the other roles are grey.
func senderColor(sender string) string {
	switch sender {
	case "user", "irc", "tool":
		return "8"
	}
	h := fnv.New32a()
	h.Write([]byte(sender))
	return nameColours[h.Sum32()%uint32(len(nameColours))]
}

// bubbleBox is the bordered box of a message in colour c.
func bubbleBox(c string) lipgloss.Style {
	return lipgloss.NewStyle().Border(lipgloss.RoundedBorder()).BorderForeground(lipgloss.Color(c)).Padding(0, 1)
}

// senderOf names the sender of a transcript record and reports whether it is
// the agent's own message.
func senderOf(name string, r sessions.Record) (string, bool) {
	switch r.Role {
	case "assistant":
		return name, true
	case "user":
		return "user", false
	case "irc:incoming":
		return "irc", false
	case "toolResult":
		return "tool", false
	}
	return r.Role, false
}

// sessionRows is the selected session: name, key, pid, state, working directory,
// transcript, start and last write time.
func (a app) sessionRows(w, room int) []string {
	if len(a.agents) == 0 {
		return []string{"no sessions"}
	}
	ag := a.agents[a.sel]
	transcript := ag.Session.Path
	if transcript == "" {
		transcript = "none"
	}
	rows := []string{
		boldStyle.Render("SESSION " + ag.Name),
		kv("key", ag.Key),
		kv("pid", fmt.Sprint(ag.PID)),
		kv("state", string(ag.State)),
		kv("cwd", ag.Cwd),
		kv("transcript", transcript),
		kv("started", stamp(ag.Session.Started)),
		kv("modified", stamp(ag.Session.Modified)),
	}
	for i := range rows {
		rows[i] = clip(rows[i], w)
	}
	return fit(rows, room)
}

// kv is one labelled detail row.
func kv(k, v string) string {
	return fmt.Sprintf("%-11s %s", k, v)
}

// cards returns the lane's session rows and their worktree dirs, windowed so the
// row sel (an index into the lane, -1 for none) stays visible. Each row leaves
// room at its left for the agent's picture.
func (a app) cards(col board.Column, sel, w, h int) ([]string, []string) {
	if h <= 0 {
		return nil, nil
	}
	start := 0
	if sel >= h {
		start = sel - h + 1
	}
	end := min(start+h, len(col.Agents))
	rows := make([]string, 0, end-start)
	dirs := make([]string, 0, end-start)
	pad := strings.Repeat(" ", miniAvatarCols+1) // the picture's cells, then a space
	for i := start; i < end; i++ {
		ag := a.agents[col.Agents[i]]
		row := clip(fmt.Sprintf("%-7d %s", ag.PID, ag.Dir()), w-len(pad))
		if i == sel {
			row = selStyle.Render(row)
		}
		rows = append(rows, pad+row)
		dirs = append(dirs, ag.Dir())
	}
	return rows, dirs
}

// errLine is the status line: the last poll error, if any.
func (a app) errLine() string {
	if a.err == nil {
		return ""
	}
	return errStyle.Render("error: " + oneLine(a.err.Error(), a.width))
}

// list returns the session rows, windowed so the selected row stays visible.
func (a app) list(w, h int) []string {
	if len(a.agents) == 0 {
		return []string{"no sessions"}
	}
	start := 0
	if a.sel >= h {
		start = a.sel - h + 1
	}
	end := min(start+h, len(a.agents))
	rows := make([]string, 0, end-start)
	for i := start; i < end; i++ {
		ag := a.agents[i]
		row := clip(fmt.Sprintf("%-8s %-7d %s", ag.State, ag.PID, ag.Name), w)
		if i == a.sel {
			row = selStyle.Render(row)
		}
		rows = append(rows, row)
	}
	return rows
}

// detail returns the last h lines of the selected session: header, transcript,
// then the newest conversation messages that fit.
func (a app) detail(w, h int) []string {
	if len(a.agents) == 0 {
		return nil
	}
	ag := a.agents[a.sel]
	var lines []string
	add := func(s string) { lines = append(lines, clip(s, w)) }

	add(boldStyle.Render(ag.Name + "  " + ag.Key))
	add(fmt.Sprintf("state %s   pid %d", ag.State, ag.PID))
	add("cwd " + ag.Cwd)
	if ag.Session.Path != "" {
		add("transcript " + ag.Session.Path)
	} else {
		add("transcript none")
	}
	add("")
	add(boldStyle.Render(fmt.Sprintf("conversation (%d)", len(ag.Session.Records))))

	lines = append(lines, tailConvo(ag.Session.Records, w, max(h-len(lines), 0))...)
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
	case string(status.Working):
		return "Working"
	case string(status.Waiting):
		return "Waiting"
	case string(status.Idle):
		return "Idle"
	}
	return lane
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
