package status

import (
	"path/filepath"
	"testing"
	"time"

	"go-teams/internal/model"
	"go-teams/internal/sessions"
	"go-teams/internal/worklog"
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

func TestLinesRosterOrderNewestTranscript(t *testing.T) {
	sess := []sessions.Session{
		{Path: "old", Cwd: "/app/ai-playground/lili", Started: now.Add(-2 * time.Hour), Modified: now, Last: sessions.Turn{Role: "user"}},
		{Path: "new", Cwd: "/app/ai-playground/lili", Started: now.Add(-time.Hour), Modified: now, Last: sessions.Turn{Role: "assistant"}},
		{Path: "jon", Cwd: "/app/ai-playground/jon", Started: now, Modified: now, Last: sessions.Turn{Role: "toolResult"}},
	}
	got := Lines(now, sess, nil)
	want := []Line{{"pm", Idle}, {"jon", Working}, {"lili", Waiting}, {"david", Idle}}
	if len(got) != len(want) {
		t.Fatalf("got %d lines, want %d", len(got), len(want))
	}
	for i := range want {
		if got[i] != want[i] {
			t.Errorf("line %d: got %+v, want %+v", i, got[i], want[i])
		}
	}
}

func TestLinesPMUsesMveekDir(t *testing.T) {
	sess := []sessions.Session{
		{Path: "pm", Cwd: "/app/mveek", Started: now, Modified: now, Last: sessions.Turn{Role: "assistant", ToolCalls: true}},
	}
	got := Lines(now, sess, nil)
	if got[0] != (Line{"pm", Working}) {
		t.Errorf("pm line = %+v, want pm working from /app/mveek", got[0])
	}
}

func TestLinesOmitsOwnersOutsideRoster(t *testing.T) {
	sess := []sessions.Session{
		{Path: "kilo", Cwd: "/app/ai-playground/kilo", Started: now, Modified: now, Last: sessions.Turn{Role: "user"}},
		{Path: "omp", Cwd: "/app/ai-playground/omp", Started: now, Modified: now, Last: sessions.Turn{Role: "user"}},
	}
	got := Lines(now, sess, nil)
	if len(got) != len(model.Roster) {
		t.Fatalf("got %d lines, want the %d roster agents", len(got), len(model.Roster))
	}
	for i, m := range model.Roster {
		if got[i].Agent != m.Agent {
			t.Errorf("line %d = %s, want %s", i, got[i].Agent, m.Agent)
		}
		if got[i].State != Idle {
			t.Errorf("%s = %s, want idle: no transcript in its dir", m.Agent, got[i].State)
		}
	}
}

func TestLinesHeartbeatPrecedence(t *testing.T) {
	sess := []sessions.Session{
		{Path: "pm", Cwd: "/app/mveek", Started: now, Modified: now, Last: sessions.Turn{Role: "user"}},
	}
	fresh := map[string]worklog.Heartbeat{
		"pm": {Time: now.Add(-time.Minute), Agent: "pm", State: "waiting"},
	}
	if got := Lines(now, sess, fresh)[0]; got != (Line{"pm", Waiting}) {
		t.Errorf("fresh heartbeat: pm = %+v, want its waiting state over the transcript's working", got)
	}
	stale := map[string]worklog.Heartbeat{
		"pm": {Time: now.Add(-StaleAfter - time.Second), Agent: "pm", State: "waiting"},
	}
	if got := Lines(now, sess, stale)[0]; got != (Line{"pm", Working}) {
		t.Errorf("stale heartbeat: pm = %+v, want the transcript's working", got)
	}
}
