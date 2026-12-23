// Package model folds work-log events into per-task state and attaches each
// owner's conversation from session transcripts.
package model

import (
	"path/filepath"

	"go-teams/internal/sessions"
	"go-teams/internal/worklog"
)

type Task struct {
	ID    string
	Title string
	Owner string
	// State is the kind of the latest event: assigned, started, done or blocked.
	State  string
	Events []worklog.Event // in log order
	// Session is the transcript the conversation came from; empty if none.
	Session      string
	Conversation []sessions.Record
}

// Build folds events into tasks, in first-seen order, and attaches each owner's conversation.
//
// The owner is the agent of the latest assigned or started event. A started
// event's session is used when that transcript is loaded. Otherwise the newest
// transcript of the owner's roster dir (base of cwd) is used. Transcripts
// for other worktrees are never attached.
func Build(events []worklog.Event, sess []sessions.Session) []*Task {
	index := make(map[string]int, len(sess))
	for i, s := range sess {
		index[s.Path] = i
	}

	var tasks []*Task
	byID := make(map[string]*Task)
	for _, ev := range events {
		t := byID[ev.TaskID]
		if t == nil {
			t = &Task{ID: ev.TaskID}
			byID[ev.TaskID] = t
			tasks = append(tasks, t)
		}
		t.Events = append(t.Events, ev)
		t.State = ev.Event
		if ev.Title != "" {
			t.Title = ev.Title
		}
		switch ev.Event {
		case worklog.Assigned, worklog.Started:
			if ev.Agent != t.Owner {
				t.Owner = ev.Agent
				t.Session = ""
			}
		}
		if ev.Event == worklog.Started && ev.Session != "" {
			t.Session = ev.Session
		}
	}

	for _, t := range tasks {
		s := pick(sess, index, t.Session, t.Owner)
		if s == nil {
			t.Session = ""
			continue
		}
		t.Session = s.Path
		t.Conversation = s.Records
	}
	return tasks
}

// Member is a roster agent and the worktree dir (base of cwd) its transcripts
// live in.
type Member struct {
	Agent string
	Dir   string
}

// Roster is the fixed set of agents, in display order.
var Roster = []Member{
	{"pm", "mveek"},
	{"jon", "jon"},
	{"lili", "lili"},
	{"david", "david"},
}

// DirOf returns the worktree dir of a roster agent.
func DirOf(agent string) (string, bool) {
	for _, m := range Roster {
		if m.Agent == agent {
			return m.Dir, true
		}
	}
	return "", false
}

func pick(sess []sessions.Session, index map[string]int, want, owner string) *sessions.Session {
	if want != "" {
		if i, ok := index[want]; ok {
			return &sess[i]
		}
	}
	dir, ok := DirOf(owner)
	if !ok {
		return nil
	}
	return Newest(sess, dir)
}

// Newest returns the newest transcript whose worktree (base of cwd) equals
// dir, or nil if there is none.
func Newest(sess []sessions.Session, dir string) *sessions.Session {
	if dir == "" {
		return nil
	}
	var best *sessions.Session
	for i := range sess {
		s := &sess[i]
		if filepath.Base(s.Cwd) != dir {
			continue
		}
		if best == nil || s.Started.After(best.Started) {
			best = s
		}
	}
	return best
}
