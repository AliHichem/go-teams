package tui

import (
	"strings"
	"testing"

	tea "charm.land/bubbletea/v2"
	"github.com/charmbracelet/lipgloss"
	"github.com/charmbracelet/x/ansi"

	"go-teams/internal/feed"
	"go-teams/internal/model"
	"go-teams/internal/status"
)

// boardApp is a board of three roster agents and one task owned by lili.
func boardApp(w, h int) app {
	return app{
		feed:      feed.New("worklog.jsonl", "sessions"),
		boardMode: true,
		width:     w,
		height:    h,
		agents:    []status.Line{{Agent: "pm"}, {Agent: "jon"}, {Agent: "lili"}},
		tasks:     []*model.Task{{ID: "T-1", Title: "build", Owner: "lili", State: "started"}},
	}
}

// lineOf is the index of the first line of lines whose unstyled text contains sub, or -1.
func lineOf(lines []string, sub string) int {
	for i, l := range lines {
		if strings.Contains(ansi.Strip(l), sub) {
			return i
		}
	}
	return -1
}

// hasAvatar reports whether imgs draws agent's picture at (x, y) in a w x h block.
func hasAvatar(imgs []tea.Image, agent string, x, y, w, h int) bool {
	for _, im := range imgs {
		if im.Image == avatarPics[agent] && im.X == x && im.Y == y && im.Width == w && im.Height == h {
			return true
		}
	}
	return false
}

// Each agent card's picture sits at the left of the card's first line, inside the agents pane border.
func TestAgentAvatarsSitOnTheirCards(t *testing.T) {
	v := boardApp(120, 40).View()
	lines := strings.Split(v.Content, "\n")
	for _, c := range []struct{ agent, head string }{{"pm", "pm manager"}, {"jon", "jon core"}, {"lili", "lili TUI"}} {
		row := lineOf(lines, c.head)
		if row < 0 {
			t.Fatalf("%s: card line %q not drawn", c.agent, c.head)
		}
		if !hasAvatar(v.Images, c.agent, 1, row, avatarCols, avatarRows) {
			t.Errorf("%s: no %dx%d picture at row %d", c.agent, avatarCols, avatarRows, row)
		}
	}
}

// The board fits the terminal width in both the side-by-side and the stacked layout.
func TestBoardFitsWidth(t *testing.T) {
	for _, w := range []int{120, 90} {
		for i, l := range strings.Split(boardApp(w, 40).View().Content, "\n") {
			if got := lipgloss.Width(l); got > w {
				t.Errorf("width %d: line %d is %d cells wide", w, i, got)
			}
		}
	}
}
