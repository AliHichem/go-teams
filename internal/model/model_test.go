package model

import (
	"testing"
	"time"

	"go-teams/internal/sessions"
	"go-teams/internal/worklog"
)

func sess(path, cwd string, started time.Time, texts ...string) sessions.Session {
	s := sessions.Session{Path: path, Cwd: cwd, Started: started}
	for _, tx := range texts {
		s.Records = append(s.Records, sessions.Record{Time: started, Role: "assistant", Text: tx})
	}
	return s
}

func ev(task, event, agent, session string) worklog.Event {
	return worklog.Event{TaskID: task, Event: event, Agent: agent, Session: session}
}

func find(t *testing.T, tasks []*Task, id string) *Task {
	t.Helper()
	for _, tk := range tasks {
		if tk.ID == id {
			return tk
		}
	}
	t.Fatalf("task %s not in result", id)
	return nil
}

func TestBuildStateAndOwner(t *testing.T) {
	events := []worklog.Event{
		{TaskID: "T-1", Event: worklog.Assigned, Agent: "lili", Title: "first"},
		{TaskID: "T-1", Event: worklog.Started, Agent: "lili"},
		{TaskID: "T-1", Event: worklog.Blocked, Agent: "lili", Note: "waiting"},
		{TaskID: "T-2", Event: worklog.Assigned, Agent: "jon"},
		{TaskID: "T-2", Event: worklog.Assigned, Agent: "david"},
	}
	tasks := Build(events, nil)

	t1 := find(t, tasks, "T-1")
	if t1.State != worklog.Blocked || t1.Owner != "lili" || t1.Title != "first" || len(t1.Events) != 3 {
		t.Errorf("T-1 = state %s owner %s title %q events %d", t1.State, t1.Owner, t1.Title, len(t1.Events))
	}
	t2 := find(t, tasks, "T-2")
	if t2.State != worklog.Assigned || t2.Owner != "david" {
		t.Errorf("T-2 = state %s owner %s, want assigned/david (latest assignment wins)", t2.State, t2.Owner)
	}
	if tasks[0].ID != "T-1" || tasks[1].ID != "T-2" {
		t.Errorf("order = %s,%s; want first-seen order", tasks[0].ID, tasks[1].ID)
	}
}

func TestBuildUsesStartedSessionWhenLoaded(t *testing.T) {
	older := time.Date(2026, 12, 22, 10, 0, 0, 0, time.UTC)
	newer := older.Add(time.Hour)
	sessions_ := []sessions.Session{
		sess("/s/lili/old.jsonl", "/app/ai-playground/lili", older, "old"),
		sess("/s/lili/new.jsonl", "/app/ai-playground/lili", newer, "new"),
	}
	events := []worklog.Event{ev("T-1", worklog.Started, "lili", "/s/lili/old.jsonl")}

	tk := find(t, Build(events, sessions_), "T-1")
	if tk.Session != "/s/lili/old.jsonl" {
		t.Errorf("Session = %q, want the started event's transcript", tk.Session)
	}
	if len(tk.Conversation) != 1 || tk.Conversation[0].Text != "old" {
		t.Errorf("Conversation = %+v, want the old transcript's records", tk.Conversation)
	}
}

func TestBuildFallsBackToNewestWorktreeSession(t *testing.T) {
	older := time.Date(2026, 12, 22, 10, 0, 0, 0, time.UTC)
	sessions_ := []sessions.Session{
		sess("/s/lili/a.jsonl", "/app/ai-playground/lili", older, "lili old"),
		sess("/s/lili/b.jsonl", "/app/ai-playground/lili", older.Add(time.Hour), "lili new"),
		sess("/s/jon/c.jsonl", "/app/ai-playground/jon", older.Add(2*time.Hour), "jon"),
	}
	cases := []struct {
		name    string
		events  []worklog.Event
		owner   string
		session string
		text    string
	}{
		{
			name:    "started without session field",
			events:  []worklog.Event{ev("T-1", worklog.Started, "lili", "")},
			owner:   "lili",
			session: "/s/lili/b.jsonl",
			text:    "lili new",
		},
		{
			name:    "started session path not loaded",
			events:  []worklog.Event{ev("T-1", worklog.Started, "lili", "/elsewhere/x.jsonl")},
			owner:   "lili",
			session: "/s/lili/b.jsonl",
			text:    "lili new",
		},
		{
			name: "reassigned owner drops previous owner's session",
			events: []worklog.Event{
				ev("T-1", worklog.Started, "lili", "/s/lili/a.jsonl"),
				{TaskID: "T-1", Event: worklog.Assigned, Agent: "jon"},
			},
			owner:   "jon",
			session: "/s/jon/c.jsonl",
			text:    "jon",
		},
		{
			name:   "owner without worktree transcripts gets no conversation",
			events: []worklog.Event{ev("T-1", worklog.Started, "ghost", "")},
			owner:  "ghost",
		},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			tk := find(t, Build(c.events, sessions_), "T-1")
			if tk.Owner != c.owner {
				t.Errorf("Owner = %q, want %q", tk.Owner, c.owner)
			}
			if tk.Session != c.session {
				t.Errorf("Session = %q, want %q", tk.Session, c.session)
			}
			if c.text == "" {
				if len(tk.Conversation) != 0 {
					t.Errorf("Conversation = %+v, want none", tk.Conversation)
				}
				return
			}
			if len(tk.Conversation) != 1 || tk.Conversation[0].Text != c.text {
				t.Errorf("Conversation = %+v, want one record %q", tk.Conversation, c.text)
			}
		})
	}
}
