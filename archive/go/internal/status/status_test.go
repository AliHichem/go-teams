package status

import (
	"path/filepath"
	"testing"
	"time"

	"go-teams/internal/sessions"
)

var now = time.Date(2026, 12, 23, 10, 30, 0, 0, time.UTC)

func TestClassifyFixtures(t *testing.T) {
	cases := []struct {
		file string
		want State
	}{
		{"user_last.jsonl", Working},
		{"assistant_tools.jsonl", Working},
		{"tool_result.jsonl", Working},
		{"answered.jsonl", Waiting},
		{"answered_then_user.jsonl", Working},
	}
	for _, c := range cases {
		s, err := sessions.Load(filepath.Join("testdata", c.file))
		if err != nil {
			t.Fatal(err)
		}
		if got := Classify(s.Last, now, now); got != c.want {
			t.Errorf("%s: got %s, want %s", c.file, got, c.want)
		}
	}
}

func TestClassifyIdle(t *testing.T) {
	working := sessions.Turn{Role: "user"}
	if got := Classify(working, time.Time{}, now); got != Idle {
		t.Errorf("no transcript write: got %s, want idle", got)
	}
	if got := Classify(working, now.Add(-StaleAfter-time.Second), now); got != Idle {
		t.Errorf("stale transcript: got %s, want idle", got)
	}
	if got := Classify(sessions.Turn{}, now, now); got != Idle {
		t.Errorf("no turn seen: got %s, want idle", got)
	}
}
