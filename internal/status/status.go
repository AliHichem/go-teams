// Package status derives each agent's live state from its newest transcript.
package status

import (
	"time"

	"go-teams/internal/model"
	"go-teams/internal/sessions"
)

// StaleAfter is how long a transcript may go unwritten before its agent counts
// as idle, whatever its last message was.
const StaleAfter = 10 * time.Minute

// State is what an agent is doing now.
type State string

const (
	Working State = "working" // a turn or a tool call is pending
	Waiting State = "waiting" // the last message is an answer; the agent waits on a person
	Idle    State = "idle"    // no transcript, or nothing written for StaleAfter
)

// Line is one agent's state.
type Line struct {
	Agent string
	State State
}

// Classify derives an agent's state from the newest turn of its transcript.
// mod is the transcript's last write time and now the reference clock.
func Classify(last sessions.Turn, mod, now time.Time) State {
	if mod.IsZero() || now.Sub(mod) > StaleAfter {
		return Idle
	}
	switch last.Role {
	case "user", "toolResult":
		return Working
	case "assistant":
		if last.ToolCalls {
			return Working
		}
		return Waiting
	}
	return Idle
}

// Lines returns every roster agent's state, in roster order, from the newest
// transcript of its worktree. An agent with no transcript is idle.
func Lines(now time.Time, sess []sessions.Session) []Line {
	lines := make([]Line, 0, len(model.Roster))
	for _, m := range model.Roster {
		st := Idle
		if s := model.Newest(sess, m.Dir); s != nil {
			st = Classify(s.Last, s.Modified, now)
		}
		lines = append(lines, Line{Agent: m.Agent, State: st})
	}
	return lines
}
