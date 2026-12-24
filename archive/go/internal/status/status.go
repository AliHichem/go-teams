// Package status derives an agent's live state from its newest transcript turn.
package status

import (
	"time"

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
