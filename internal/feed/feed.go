// Package feed reads the omp processes running now and the transcript each one
// names. Each Poll reads only what was appended since the previous one.
package feed

import (
	"os"
	"path/filepath"

	"go-teams/internal/discover"
	"go-teams/internal/sessions"
)

// Feed is not safe for concurrent use; poll from one goroutine at a time.
type Feed struct {
	procRoot string
	termDir  string                 // omp's terminal-to-transcript map; see discover.Scan
	trs      map[string]*transcript // by transcript path, for the transcripts seen by the last Poll
	live     []LiveSession          // omp processes seen by the last Poll
}

type transcript struct {
	r    *sessions.Reader
	recs []sessions.Record
}

// LiveSession is one omp process found by the last Poll's process scan.
type LiveSession struct {
	discover.Process
	// Session is the transcript named by Process.Path, read up to the last
	// Poll. It is zero when the process has no transcript path.
	Session sessions.Session
}

// New follows the omp processes under /proc, with transcripts resolved through
// ~/.omp/agent/terminal-sessions.
func New() *Feed {
	home, _ := os.UserHomeDir()
	return &Feed{
		procRoot: "/proc",
		termDir:  filepath.Join(home, ".omp", "agent", "terminal-sessions"),
		trs:      make(map[string]*transcript),
	}
}

// Poll scans the omp processes and reads what was appended to their transcripts
// since the previous call. A failing transcript does not stop the others; the
// first error is returned alongside the processes.
func (f *Feed) Poll() error {
	procs, err := discover.Scan(f.procRoot, f.termDir)
	if err != nil {
		return err
	}

	var first error
	// Two processes may name the same transcript; it is read once per poll.
	cur := make(map[string]sessions.Session, len(procs))
	live := make([]LiveSession, 0, len(procs))
	for _, pr := range procs {
		ls := LiveSession{Process: pr}
		if pr.Path != "" {
			s, ok := cur[pr.Path]
			if !ok {
				var err error
				s, err = f.readTranscript(pr.Path)
				if err != nil && first == nil {
					first = err
				}
				cur[pr.Path] = s
			}
			ls.Session = s
		}
		live = append(live, ls)
	}
	for p := range f.trs {
		if _, ok := cur[p]; !ok {
			delete(f.trs, p)
		}
	}
	f.live = live
	return first
}

// readTranscript returns the transcript at p with every record read so far.
func (f *Feed) readTranscript(p string) (sessions.Session, error) {
	tr := f.trs[p]
	if tr == nil {
		tr = &transcript{r: sessions.NewReader(p)}
		f.trs[p] = tr
	}
	recs, err := tr.r.Next()
	if tr.r.Restarted() {
		tr.recs = nil
	}
	tr.recs = append(tr.recs, recs...)
	return sessions.Session{
		Path:     p,
		ID:       tr.r.ID,
		Cwd:      tr.r.Cwd,
		Title:    tr.r.Title,
		Started:  tr.r.Started,
		Modified: tr.r.Modified,
		Last:     tr.r.Last,
		Records:  tr.recs,
	}, err
}

// Live returns the omp processes seen by the last Poll, sorted by PID.
func (f *Feed) Live() []LiveSession {
	return f.live
}
