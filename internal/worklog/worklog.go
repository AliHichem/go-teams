// Package worklog reads the shared agent work log: append-only JSONL owned by core.
// Read-only. Unknown fields and unknown events are ignored.
package worklog

import (
	"encoding/json"
	"path/filepath"
	"time"

	"go-teams/internal/tail"
)

// Event kinds. Any other event name is skipped by Parse.
const (
	Assigned = "assigned"
	Started  = "started"
	Done     = "done"
	Blocked  = "blocked"
)

type Event struct {
	Time   time.Time // zero if ts is missing or unparseable
	Agent  string
	TaskID string
	Event  string
	Title  string
	Note   string
	// Session is the absolute omp session file path from a started event.
	// Empty when absent or not absolute.
	Session string
}

type wire struct {
	TS      string `json:"ts"`
	Agent   string `json:"agent"`
	TaskID  string `json:"task_id"`
	Event   string `json:"event"`
	Title   string `json:"title"`
	Note    string `json:"note"`
	Session string `json:"session"`
}

// Parse decodes one log line. It returns false for lines that are not JSON,
// have no task id, or carry an event kind outside the known set.
func Parse(line []byte) (Event, bool) {
	var w wire
	if err := json.Unmarshal(line, &w); err != nil {
		return Event{}, false
	}
	switch w.Event {
	case Assigned, Started, Done, Blocked:
	default:
		return Event{}, false
	}
	if w.TaskID == "" {
		return Event{}, false
	}
	ts, _ := time.Parse(time.RFC3339, w.TS)
	ev := Event{
		Time:   ts,
		Agent:  w.Agent,
		TaskID: w.TaskID,
		Event:  w.Event,
		Title:  w.Title,
		Note:   w.Note,
	}
	if filepath.IsAbs(w.Session) {
		ev.Session = w.Session
	}
	return ev, true
}

// Reader yields events appended to the log since the previous call.
type Reader struct {
	t *tail.Tailer
}

func NewReader(path string) *Reader {
	return &Reader{t: tail.New(path)}
}

// Restarted reports whether the log was truncated or replaced since the
// previous call; the events from before that are no longer in the log.
func (r *Reader) Restarted() bool {
	return r.t.Restarted()
}

// Next returns the valid events appended since the previous call.
func (r *Reader) Next() ([]Event, error) {
	lines, err := r.t.Next()
	if err != nil {
		return nil, err
	}
	var evs []Event
	for _, line := range lines {
		if ev, ok := Parse(line); ok {
			evs = append(evs, ev)
		}
	}
	return evs, nil
}
