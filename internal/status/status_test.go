package status

import (
	"path/filepath"
	"testing"
	"time"

	"go-teams/internal/model"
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

func TestLinesUseNewestTranscriptOfWorktree(t *testing.T) {
	sess := []sessions.Session{
		{Path: "old", Cwd: "/app/ai-playground/lili", Started: now.Add(-2 * time.Hour), Modified: now, Last: sessions.Turn{Role: "user"}},
		{Path: "new", Cwd: "/app/ai-playground/lili", Started: now.Add(-time.Hour), Modified: now, Last: sessions.Turn{Role: "assistant"}},
		{Path: "jon", Cwd: "/app/ai-playground/jon", Started: now, Modified: now, Last: sessions.Turn{Role: "toolResult"}},
	}
	got := Lines(now, sess, []string{"lili", "david", "jon"})
	want := []Line{{"lili", Waiting}, {"david", Idle}, {"jon", Working}}
	if len(got) != len(want) {
		t.Fatalf("got %d lines, want %d", len(got), len(want))
	}
	for i := range want {
		if got[i] != want[i] {
			t.Errorf("line %d: got %+v, want %+v", i, got[i], want[i])
		}
	}
}

func TestOwnersDistinctInOrder(t *testing.T) {
	tasks := []*model.Task{{Owner: "lili"}, {Owner: ""}, {Owner: "jon"}, {Owner: "lili"}}
	got := Owners(tasks)
	if len(got) != 2 || got[0] != "lili" || got[1] != "jon" {
		t.Errorf("Owners = %v, want [lili jon]", got)
	}
}
