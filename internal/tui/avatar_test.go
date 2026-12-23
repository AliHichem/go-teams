package tui

import (
	"bytes"
	"strings"
	"testing"

	"github.com/charmbracelet/lipgloss"
)

// Both renderings must take the same cell block, or the agent cards shift when
// the terminal changes.
func TestAvatarSameCellSize(t *testing.T) {
	for agent, id := range avatarIDs {
		kitty := placeholderRows(id)
		fallback := initialsRows(agent)
		if len(kitty) != avatarRows || len(fallback) != avatarRows {
			t.Fatalf("%s: rows kitty=%d fallback=%d, want %d", agent, len(kitty), len(fallback), avatarRows)
		}
		for r := range avatarRows {
			if w := lipgloss.Width(kitty[r]); w != avatarCols {
				t.Errorf("%s kitty row %d width %d, want %d", agent, r, w, avatarCols)
			}
			if w := lipgloss.Width(fallback[r]); w != avatarCols {
				t.Errorf("%s fallback row %d width %d, want %d", agent, r, w, avatarCols)
			}
		}
	}
}

// Every roster avatar is uploaded once, in chunks of at most 4096 base64 bytes.
func TestTransmitAvatarsChunks(t *testing.T) {
	var buf bytes.Buffer
	if err := transmitAvatars(&buf); err != nil {
		t.Fatal(err)
	}
	out := buf.String()
	if n := strings.Count(out, "a=T,U=1"); n != len(avatarIDs) {
		t.Errorf("transmit headers = %d, want %d", n, len(avatarIDs))
	}
	for _, seg := range strings.Split(out, "\x1b\\") {
		if i := strings.IndexByte(seg, ';'); i >= 0 && len(seg)-i-1 > 4096 {
			t.Errorf("chunk of %d bytes exceeds 4096", len(seg)-i-1)
		}
	}
}
