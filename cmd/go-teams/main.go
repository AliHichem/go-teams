// Command go-teams prints the team state from the shared work log and omp session transcripts.
// Read-only: it never writes to either source.
package main

import (
	"flag"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"strings"
	"time"

	"go-teams/internal/feed"
	"go-teams/internal/model"
	"go-teams/internal/sessions"
	"go-teams/internal/tui"
	"go-teams/internal/worklog"
)

const defaultWorklog = "/app/ai-playground/__shared__/worklog.jsonl"

func main() {
	worklogPath := flag.String("worklog", envOr("WORKLOG_FILE", defaultWorklog), "work log JSONL (env WORKLOG_FILE)")
	sessionsRoot := flag.String("sessions", "", "omp sessions root (default ~/.omp/agent/sessions)")
	tailN := flag.Int("tail", 5, "conversation messages to print per task with -print")
	printOnly := flag.Bool("print", false, "print a snapshot and exit instead of the live view")
	flag.Usage = func() {
		fmt.Fprintln(os.Stderr, "usage: go-teams [flags]")
		fmt.Fprintln(os.Stderr, "live view keys: tab switches list and board; up/k, down/j move; left/right change lane on the board; q quits")
		flag.PrintDefaults()
	}
	flag.Parse()

	root := *sessionsRoot
	if root == "" {
		home, err := os.UserHomeDir()
		if err != nil {
			fail(err)
		}
		root = filepath.Join(home, ".omp", "agent", "sessions")
	}
	if *printOnly {
		if err := run(os.Stdout, *worklogPath, root, *tailN); err != nil {
			fail(err)
		}
		return
	}
	if err := tui.Run(feed.New(*worklogPath, root)); err != nil {
		fail(err)
	}
}

func run(w io.Writer, worklogPath, sessionsRoot string, tailN int) error {
	events, _, err := worklog.NewReader(worklogPath).Next()
	if err != nil {
		return err
	}
	paths, err := sessions.Discover(sessionsRoot)
	if err != nil {
		return err
	}
	var sess []sessions.Session
	for _, p := range paths {
		s, err := sessions.Load(p)
		if err != nil {
			return err
		}
		sess = append(sess, s)
	}
	render(w, model.Build(events, sess), tailN)
	return nil
}

func render(w io.Writer, tasks []*model.Task, tailN int) {
	for _, t := range tasks {
		owner := t.Owner
		if owner == "" {
			owner = "-"
		}
		fmt.Fprintf(w, "%s  %-8s %-9s %s\n", t.ID, owner, t.State, t.Title)
		for _, ev := range t.Events {
			line := fmt.Sprintf("    %s  %-9s %s", ev.Time.Format(time.RFC3339), ev.Event, ev.Agent)
			if ev.Note != "" {
				line += "  " + oneLine(ev.Note, 120)
			}
			fmt.Fprintln(w, line)
		}
		if t.Session == "" {
			fmt.Fprintln(w, "    conversation: none")
			continue
		}
		fmt.Fprintf(w, "    conversation: %d messages from %s\n", len(t.Conversation), t.Session)
		msgs := t.Conversation
		if len(msgs) > tailN {
			msgs = msgs[len(msgs)-tailN:]
		}
		for _, m := range msgs {
			fmt.Fprintf(w, "      %s  %-14s %s\n", m.Time.Format(time.RFC3339), m.Role, oneLine(m.Text, 120))
		}
	}
}

// oneLine collapses whitespace and truncates to max runes.
func oneLine(s string, max int) string {
	f := strings.Join(strings.Fields(s), " ")
	r := []rune(f)
	if len(r) > max {
		return string(r[:max]) + "…"
	}
	return f
}

func envOr(key, def string) string {
	if v := os.Getenv(key); v != "" {
		return v
	}
	return def
}

func fail(err error) {
	fmt.Fprintln(os.Stderr, "go-teams:", err)
	os.Exit(1)
}
