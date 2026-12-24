// Package model folds the live omp processes into the agents the TUI shows.
package model

import (
	"fmt"
	"path/filepath"
	"strings"
	"time"

	"go-teams/internal/feed"
	"go-teams/internal/sessions"
	"go-teams/internal/status"
)

// Agent is one running omp session.
type Agent struct {
	// Key identifies the agent: the session ID, or "pid:<n>" when the process
	// has no transcript.
	Key   string
	PID   int
	Cwd   string // working directory of the process
	Name  string // trimmed title, else the base of Cwd
	State status.State
	// Session is the transcript the agent's conversation comes from; zero when
	// the process has none.
	Session sessions.Session
}

// Dir is the base of the agent's working directory. Avatars are keyed by it.
func (a Agent) Dir() string {
	return filepath.Base(a.Cwd)
}

// Fold returns one agent per live process, in the order given. State is
// derived from each transcript's newest turn as of now.
func Fold(live []feed.LiveSession, now time.Time) []Agent {
	agents := make([]Agent, 0, len(live))
	for _, ls := range live {
		a := Agent{
			Key:     ls.Session.ID,
			PID:     ls.PID,
			Cwd:     ls.Cwd,
			Name:    strings.TrimSpace(ls.Session.Title),
			State:   status.Classify(ls.Session.Last, ls.Session.Modified, now),
			Session: ls.Session,
		}
		if a.Key == "" {
			a.Key = fmt.Sprintf("pid:%d", ls.PID)
		}
		if a.Name == "" {
			a.Name = filepath.Base(ls.Cwd)
		}
		agents = append(agents, a)
	}
	return agents
}
