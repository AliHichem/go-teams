package worklog

import (
	"testing"
)

func TestReaderFixture(t *testing.T) {
	evs, _, err := NewReader("testdata/worklog.jsonl").Next()
	if err != nil {
		t.Fatal(err)
	}

	// Kept: T-001 assigned, T-002 started (absolute session), T-003 started
	// (relative session dropped), T-002 done. Dropped: unknown event kind,
	// non-JSON line, record without task id.
	want := []struct {
		task, event, agent, session string
	}{
		{"T-001", Assigned, "pm", ""},
		{"T-002", Started, "jon", "/home/agent/.omp/agent/sessions/--app-ai-playground-jon--/2026-12-22T23-12-00-000Z_abc.jsonl"},
		{"T-003", Started, "lili", ""},
		{"T-002", Done, "jon", ""},
	}
	if len(evs) != len(want) {
		t.Fatalf("got %d events, want %d: %+v", len(evs), len(want), evs)
	}
	for i, w := range want {
		ev := evs[i]
		if ev.TaskID != w.task || ev.Event != w.event || ev.Agent != w.agent || ev.Session != w.session {
			t.Errorf("event %d = %+v, want task=%s event=%s agent=%s session=%q",
				i, ev, w.task, w.event, w.agent, w.session)
		}
	}
}

func TestParseTimestamp(t *testing.T) {
	ev, ok := Parse([]byte(`{"ts":"2026-12-22T22:19:10Z","agent":"pm","task_id":"T-1","event":"done"}`))
	if !ok {
		t.Fatal("valid line rejected")
	}
	if ev.Time.Year() != 2026 || ev.Time.Hour() != 22 {
		t.Errorf("Time = %v, want 2026-12-22 22:19 UTC", ev.Time)
	}

	ev, ok = Parse([]byte(`{"ts":"not a time","agent":"pm","task_id":"T-1","event":"done"}`))
	if !ok {
		t.Fatal("line with bad ts rejected; it should keep the event with zero time")
	}
	if !ev.Time.IsZero() {
		t.Errorf("Time = %v, want zero", ev.Time)
	}
}
