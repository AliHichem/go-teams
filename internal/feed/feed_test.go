package feed

import (
	"os"
	"path/filepath"
	"testing"

	"go-teams/internal/model"
	"go-teams/internal/worklog"
)

func appendFile(t *testing.T, path, s string) {
	t.Helper()
	f, err := os.OpenFile(path, os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0o644)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	if _, err := f.WriteString(s); err != nil {
		t.Fatal(err)
	}
}

func pollOK(t *testing.T, f *Feed) []*model.Task {
	t.Helper()
	tasks, err := f.Poll()
	if err != nil {
		t.Fatal(err)
	}
	return tasks
}

func TestPollFollowsAppendsWithoutRepeats(t *testing.T) {
	dir := t.TempDir()
	wl := filepath.Join(dir, "worklog.jsonl")
	root := filepath.Join(dir, "sessions")
	sessDir := filepath.Join(root, "--app-x-lili--")
	if err := os.MkdirAll(sessDir, 0o755); err != nil {
		t.Fatal(err)
	}
	transcript := filepath.Join(sessDir, "s.jsonl")
	appendFile(t, wl, `{"ts":"2026-12-22T23:14:30Z","agent":"lili","task_id":"T-003","event":"assigned"}`+"\n")
	appendFile(t, transcript, `{"type":"session","timestamp":"2026-12-22T21:46:17.755Z","cwd":"/app/x/lili"}`+"\n")
	appendFile(t, transcript, `{"type":"message","timestamp":"2026-12-22T21:47:00Z","message":{"role":"user","content":"hello"}}`+"\n")

	f := New(wl, root)
	tasks := pollOK(t, f)
	if len(tasks) != 1 || len(tasks[0].Events) != 1 || len(tasks[0].Conversation) != 1 {
		t.Fatalf("first poll: tasks=%d, want one task with 1 event and 1 message", len(tasks))
	}

	appendFile(t, wl, `{"ts":"2026-12-22T23:15:40Z","agent":"lili","task_id":"T-003","event":"started"}`+"\n")
	appendFile(t, transcript, `{"type":"message","timestamp":"2026-12-22T21:48:00Z","message":{"role":"assistant","content":"world"}}`+"\n")
	tasks = pollOK(t, f)
	if len(tasks[0].Events) != 2 || tasks[0].State != worklog.Started {
		t.Fatalf("after append: events=%d state=%q, want 2 events in state started", len(tasks[0].Events), tasks[0].State)
	}
	if got := tasks[0].Conversation; len(got) != 2 || got[1].Text != "world" {
		t.Fatalf("after append: conversation=%+v, want hello then world", got)
	}

	tasks = pollOK(t, f)
	if len(tasks[0].Events) != 2 || len(tasks[0].Conversation) != 2 {
		t.Fatalf("idle poll: events=%d conversation=%d, want 2 and 2", len(tasks[0].Events), len(tasks[0].Conversation))
	}
}

func TestPollDropsEventsWhenWorklogReplaced(t *testing.T) {
	dir := t.TempDir()
	wl := filepath.Join(dir, "worklog.jsonl")
	appendFile(t, wl, `{"ts":"2026-12-22T23:14:30Z","agent":"pm","task_id":"T-001","event":"assigned"}`+"\n")
	f := New(wl, filepath.Join(dir, "absent"))
	pollOK(t, f)

	next := wl + ".next"
	body := `{"ts":"2026-12-22T23:20:00Z","agent":"pm","task_id":"T-009","event":"assigned"}` + "\n" +
		`{"ts":"2026-12-22T23:21:00Z","agent":"pm","task_id":"T-009","event":"done"}` + "\n"
	if err := os.WriteFile(next, []byte(body), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(next, wl); err != nil {
		t.Fatal(err)
	}

	tasks, err := f.Poll()
	if err != nil {
		t.Fatal(err)
	}
	if len(tasks) != 1 || tasks[0].ID != "T-009" || len(tasks[0].Events) != 2 {
		t.Fatalf("after replacement: got %d tasks, want only T-009 with 2 events (T-001 must be gone)", len(tasks))
	}
}
