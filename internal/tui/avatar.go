package tui

import (
	"embed"
	"encoding/base64"
	"fmt"
	"io"
	"os"
	"strings"
	"unicode/utf8"

	"github.com/charmbracelet/lipgloss"
)

// An avatar is avatarCols by avatarRows cells in both renderings, so the agent
// cards keep their layout whichever one the terminal gets.
const (
	avatarCols = 4
	avatarRows = 2
)

// avatarFS holds the DiceBear critters PNGs, one per roster seed. See
// avatars/README.md.
//
//go:embed avatars/*.png
var avatarFS embed.FS

// avatarIDs maps each roster seed to its kitty image id. Ids stay below 256
// because the placeholder encodes the id in the foreground colour.
var avatarIDs = map[string]int{"pm": 1, "jon": 2, "lili": 3, "david": 4}

// kittyPlaceholder is U+10EEEE, the kitty graphics unicode placeholder. Each
// placeholder cell shows part of a virtual image placement. The diacritics
// after the first cell of a row are omitted: kitty infers the column from the
// cell to the left.
const kittyPlaceholder = "\U0010EEEE"

// rowDiacritics are the kitty row marks for rows 0 and 1; colZero is column 0.
var (
	rowDiacritics = [avatarRows]string{"\u0305", "\u030D"}
	colZero       = "\u0305"
)

// kittyOn reports whether the terminal speaks the kitty graphics protocol.
var kittyOn = os.Getenv("KITTY_WINDOW_ID") != "" || os.Getenv("TERM") == "xterm-kitty"

// transmitAvatars uploads every avatar and creates its virtual placement, so
// the placeholders in the cards draw it. Images stay in the terminal across
// redraws, so this runs once before the program starts.
func transmitAvatars(w io.Writer) error {
	for agent, id := range avatarIDs {
		data, err := avatarFS.ReadFile("avatars/" + agent + ".png")
		if err != nil {
			return err
		}
		enc := base64.StdEncoding.EncodeToString(data)
		first := true
		for len(enc) > 0 {
			n := min(4096, len(enc))
			more := 0
			if n < len(enc) {
				more = 1
			}
			if first {
				fmt.Fprintf(w, "\x1b_Ga=T,U=1,f=100,i=%d,c=%d,r=%d,q=2,m=%d;%s\x1b\\", id, avatarCols, avatarRows, more, enc[:n])
				first = false
			} else {
				fmt.Fprintf(w, "\x1b_Gm=%d;%s\x1b\\", more, enc[:n])
			}
			enc = enc[n:]
		}
	}
	return nil
}

// clearAvatars frees the uploaded avatar images when the program exits.
func clearAvatars(w io.Writer) {
	fmt.Fprint(w, "\x1b_Ga=d,d=A,q=2\x1b\\")
}

// avatar returns the agent's avatar as avatarRows lines of avatarCols cells.
// Kitty terminals show the critter; anything else gets the initials on the
// agent's colour, in the same cell block.
func avatar(agent string) []string {
	if id, ok := avatarIDs[agent]; ok && kittyOn {
		return placeholderRows(id)
	}
	return initialsRows(agent)
}

// placeholderRows is the kitty placeholder grid for image id, one line per
// image row.
func placeholderRows(id int) []string {
	rows := make([]string, avatarRows)
	for r := range rows {
		var b strings.Builder
		fmt.Fprintf(&b, "\x1b[38;5;%dm", id)
		for c := range avatarCols {
			b.WriteString(kittyPlaceholder)
			if c == 0 {
				b.WriteString(rowDiacritics[r])
				b.WriteString(colZero)
			}
		}
		b.WriteString("\x1b[39m")
		rows[r] = b.String()
	}
	return rows
}

// initialsRows is the fallback avatar: a blank colour block with the agent's
// initials on the second line.
func initialsRows(agent string) []string {
	color := members[agent].color
	if color == "" {
		color = "7"
	}
	style := lipgloss.NewStyle().Background(lipgloss.Color(color)).Foreground(lipgloss.Color("0")).Bold(true)
	initials := strings.ToUpper(agent)
	if utf8.RuneCountInString(initials) > 2 {
		initials = string([]rune(initials)[:2])
	}
	pad := avatarCols - utf8.RuneCountInString(initials)
	left := pad / 2
	mid := strings.Repeat(" ", left) + initials + strings.Repeat(" ", pad-left)
	return []string{style.Render(strings.Repeat(" ", avatarCols)), style.Render(mid)}
}
