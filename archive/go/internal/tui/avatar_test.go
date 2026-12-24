package tui

import (
	"strings"
	"testing"

	tea "charm.land/bubbletea/v2"
	"github.com/charmbracelet/lipgloss"
	"github.com/charmbracelet/x/ansi"

	"go-teams/internal/model"
	"go-teams/internal/status"
)

// boardApp is a board of three sessions, one per worktree dir that has an avatar.
func boardApp(w, h int) app {
	return app{
		boardMode: true,
		width:     w,
		height:    h,
		agents: []model.Agent{
			{Name: "Review mveek", Key: "s1", PID: 1, Cwd: "/app/x/mveek", State: status.Working},
			{Name: "Review jon", Key: "s2", PID: 2, Cwd: "/app/x/jon", State: status.Waiting},
			{Name: "Review lili", Key: "s3", PID: 3, Cwd: "/app/x/lili", State: status.Idle},
		},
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

// hasAvatar reports whether imgs draws dir's picture at (x, y) in a w x h block.
func hasAvatar(imgs []tea.Image, dir string, x, y, w, h int) bool {
	for _, im := range imgs {
		if im.Image == avatarPics[dir] && im.X == x && im.Y == y && im.Width == w && im.Height == h {
			return true
		}
	}
	return false
}

// Each session card's picture sits at the left of the card's first line, inside the agents pane border.
func TestAgentAvatarsSitOnTheirCards(t *testing.T) {
	v := boardApp(120, 40).View()
	lines := strings.Split(v.Content, "\n")
	for _, c := range []struct{ dir, name string }{{"mveek", "Review mveek"}, {"jon", "Review jon"}, {"lili", "Review lili"}} {
		row := lineOf(lines, c.name)
		if row < 0 {
			t.Fatalf("%s: card line %q not drawn", c.dir, c.name)
		}
		if !hasAvatar(v.Images, c.dir, 1, row, avatarCols, avatarRows) {
			t.Errorf("%s: no %dx%d picture at row %d", c.dir, avatarCols, avatarRows, row)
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
