package tui

import (
	"regexp"
	"testing"
	"time"

	"go-teams/internal/sessions"

	"github.com/charmbracelet/lipgloss"
	"github.com/muesli/termenv"
)

// A CI environment makes termenv report Ascii on a real terminal. The override
// must restore colour there, and must leave NO_COLOR, TERM=dumb and pipes alone.
func TestColourProfile(t *testing.T) {
	cases := []struct {
		name      string
		detected  termenv.Profile
		noColor   bool
		term      string
		colorterm string
		tty       bool
		want      termenv.Profile
	}{
		{"CI on terminal, truecolor", termenv.Ascii, false, "xterm-256color", "truecolor", true, termenv.TrueColor},
		{"CI on terminal, no COLORTERM", termenv.Ascii, false, "xterm-256color", "", true, termenv.ANSI256},
		{"NO_COLOR keeps Ascii", termenv.Ascii, true, "xterm-256color", "truecolor", true, termenv.Ascii},
		{"TERM=dumb keeps Ascii", termenv.Ascii, false, "dumb", "truecolor", true, termenv.Ascii},
		{"pipe keeps Ascii", termenv.Ascii, false, "xterm-256color", "truecolor", false, termenv.Ascii},
		{"detected colour is kept", termenv.ANSI, false, "xterm-256color", "truecolor", true, termenv.ANSI},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			got := colourProfile(c.detected, c.noColor, c.term, c.colorterm, c.tty)
			if got != c.want {
				t.Fatalf("colourProfile = %v, want %v", got, c.want)
			}
		})
	}
}

// A conversation bubble must carry SGR escapes under a colour profile.
func TestBubbleEmitsSGRUnderColourProfile(t *testing.T) {
	prev := lipgloss.ColorProfile()
	lipgloss.SetColorProfile(termenv.TrueColor)
	t.Cleanup(func() { lipgloss.SetColorProfile(prev) })

	r := sessions.Record{Time: time.Date(2026, 12, 23, 2, 0, 0, 0, time.UTC), Role: "assistant", Text: "hello"}
	out := bubble("jon", r, 40, 20, false)
	if !regexp.MustCompile(`\x1b\[[0-9;]*m`).MatchString(out) {
		t.Fatalf("bubble has no SGR escape: %q", out)
	}
}
