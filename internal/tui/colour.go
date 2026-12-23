package tui

import (
	"os"

	"github.com/charmbracelet/lipgloss"
	"github.com/muesli/termenv"
)

// ensureColour sets the colour profile lipgloss renders with. termenv reports
// Ascii whenever CI is set, because it assumes no terminal, even on an
// interactive stdout. colourProfile overrides only that case.
func ensureColour() {
	fi, err := os.Stdout.Stat()
	tty := err == nil && fi.Mode()&os.ModeCharDevice != 0
	lipgloss.SetColorProfile(colourProfile(
		lipgloss.ColorProfile(),
		os.Getenv("NO_COLOR") != "",
		os.Getenv("TERM"),
		os.Getenv("COLORTERM"),
		tty,
	))
}

// colourProfile is the profile to render with, given the detected one. NO_COLOR,
// TERM=dumb and a non-terminal stdout keep the detected profile. An Ascii
// detection on a terminal is upgraded to the best colour the environment
// advertises.
func colourProfile(detected termenv.Profile, noColor bool, term, colorterm string, tty bool) termenv.Profile {
	if detected != termenv.Ascii || noColor || term == "dumb" || !tty {
		return detected
	}
	if colorterm == "truecolor" || colorterm == "24bit" {
		return termenv.TrueColor
	}
	return termenv.ANSI256
}
