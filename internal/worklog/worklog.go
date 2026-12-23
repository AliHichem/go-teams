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

	// HeartbeatEvent is the event name of an agent status line. It has no task.
	HeartbeatEvent = "heartbeat"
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
	State   string `json:"state"`
}

// Heartbeat is an agent's self-reported state, from a heartbeat line.
type Heartbeat struct {
	Time  time.Time // zero if ts is missing or unparseable
	Agent string
	State string // working, waiting or idle
	Note  string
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

// ParseHeartbeat decodes one heartbeat line. It returns false for lines that
// are not heartbeats, have no agent, or carry a state outside working, waiting
// and idle.
func ParseHeartbeat(line []byte) (Heartbeat, bool) {
	var w wire
	if err := json.Unmarshal(line, &w); err != nil || w.Event != HeartbeatEvent || w.Agent == "" {
		return Heartbeat{}, false
	}
	switch w.State {
	case "working", "waiting", "idle":
	default:
		return Heartbeat{}, false
	}
	ts, _ := time.Parse(time.RFC3339, w.TS)
	return Heartbeat{Time: ts, Agent: w.Agent, State: w.State, Note: w.Note}, true
}

// Reader yields events and heartbeats appended to the log since the previous call.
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

// Next returns the valid events and heartbeats appended since the previous call.
func (r *Reader) Next() ([]Event, []Heartbeat, error) {
	lines, err := r.t.Next()
	if err != nil {
		return nil, nil, err
	}
	var evs []Event
	var beats []Heartbeat
	for _, line := range lines {
		if ev, ok := Parse(line); ok {
			evs = append(evs, ev)
		} else if hb, ok := ParseHeartbeat(line); ok {
			beats = append(beats, hb)
		}
	}
	return evs, beats, nil
}
