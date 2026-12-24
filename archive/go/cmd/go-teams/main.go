// Command go-teams shows the running omp sessions and their conversations.
// Read-only: it reads the process table and the transcripts the sessions name;
// it never writes to either.
package main

import (
	"flag"
	"fmt"
	"io"
	"os"
	"strings"
	"time"

	"go-teams/internal/feed"
	"go-teams/internal/model"
	"go-teams/internal/tui"
)

func main() {
	tailN := flag.Int("tail", 5, "conversation messages to print per session with -print")
	printOnly := flag.Bool("print", false, "print a snapshot and exit instead of the live view")
	flag.Usage = func() {
		fmt.Fprintln(os.Stderr, "usage: go-teams [-print] [-tail N]")
		flag.PrintDefaults()
	}
	flag.Parse()

	if *printOnly {
		if err := run(os.Stdout, *tailN); err != nil {
			fail(err)
		}
		return
	}
	if err := tui.Run(feed.New()); err != nil {
		fail(err)
	}
}

func run(w io.Writer, tailN int) error {
	f := feed.New()
	if err := f.Poll(); err != nil {
		return err
	}
	render(w, model.Fold(f.Live(), time.Now()), tailN)
	return nil
}

func render(w io.Writer, agents []model.Agent, tailN int) {
	fmt.Fprintf(w, "%d running omp sessions\n", len(agents))
	for _, ag := range agents {
		fmt.Fprintf(w, "\n%-8s %s  pid %d  %s\n", ag.State, ag.Name, ag.PID, ag.Cwd)
		fmt.Fprintf(w, "  key %s\n", ag.Key)
		if ag.Session.Path != "" {
			fmt.Fprintf(w, "  transcript %s\n", ag.Session.Path)
		}
		recs := ag.Session.Records
		for _, r := range recs[max(len(recs)-tailN, 0):] {
			fmt.Fprintf(w, "  %s %-14s %s\n", r.Time.Format(time.RFC3339), r.Role, oneLine(r.Text, 120))
		}
	}
}

// oneLine collapses whitespace and truncates to n runes.
func oneLine(s string, n int) string {
	f := strings.Join(strings.Fields(s), " ")
	if r := []rune(f); len(r) > n {
		return string(r[:n]) + "..."
	}
	return f
}

func fail(err error) {
	fmt.Fprintln(os.Stderr, "go-teams:", err)
	os.Exit(1)
}
