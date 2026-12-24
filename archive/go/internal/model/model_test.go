package model

import (
	"testing"
	"time"

	"go-teams/internal/discover"
	"go-teams/internal/feed"
	"go-teams/internal/sessions"
	"go-teams/internal/status"
)

var now = time.Date(2026, 12, 23, 10, 30, 0, 0, time.UTC)

func TestFoldNamesAndKeysSessions(t *testing.T) {
	live := []feed.LiveSession{
		{
			Process: discover.Process{PID: 10, Cwd: "/app/x/jon", Path: "t.jsonl"},
			Session: sessions.Session{ID: "s1", Title: "  Review dust  ", Modified: now, Last: sessions.Turn{Role: "user"}},
		},
		{
			Process: discover.Process{PID: 11, Cwd: "/app/x/lili"},
		},
	}
	got := Fold(live, now)
	if len(got) != 2 {
		t.Fatalf("got %d agents, want 2", len(got))
	}
	a := got[0]
	if a.Key != "s1" || a.Name != "Review dust" || a.State != status.Working || a.PID != 10 || a.Dir() != "jon" {
		t.Errorf("session = %+v", a)
	}
	b := got[1]
	if b.Key != "pid:11" || b.Name != "lili" || b.State != status.Idle {
		t.Errorf("process without transcript = %+v", b)
	}
}
