package sessions

import (
	"testing"
	"time"
)

const fixture = "testdata/--app-ai-playground-lili--/2026-12-22T21-46-17-755Z_01.jsonl"

func TestLoadKeepsOnlyConversationRecords(t *testing.T) {
	s, err := Load(fixture)
	if err != nil {
		t.Fatal(err)
	}
	if s.Cwd != "/app/ai-playground/lili" {
		t.Errorf("Cwd = %q", s.Cwd)
	}
	wantStart := time.Date(2026, 12, 22, 21, 46, 17, 755_000_000, time.UTC)
	if !s.Started.Equal(wantStart) {
		t.Errorf("Started = %v, want %v", s.Started, wantStart)
	}

	// Kept: user string content, assistant text part (thinking and toolCall
	// dropped), custom irc message. Dropped: title, model_change, toolCall-only
	// assistant message, model_usage.
	want := []struct{ role, text string }{
		{"user", "Start T-003"},
		{"assistant", "Reading files"},
		{"irc:incoming", "PM: ack"},
	}
	if len(s.Records) != len(want) {
		t.Fatalf("got %d records, want %d: %+v", len(s.Records), len(want), s.Records)
	}
	for i, w := range want {
		r := s.Records[i]
		if r.Role != w.role || r.Text != w.text {
			t.Errorf("record %d = {%s %q}, want {%s %q}", i, r.Role, r.Text, w.role, w.text)
		}
	}
}

func TestDiscoverMissingRoot(t *testing.T) {
	paths, err := Discover("testdata/does-not-exist")
	if err != nil {
		t.Fatal(err)
	}
	if len(paths) != 0 {
		t.Errorf("paths = %v, want none", paths)
	}
}
