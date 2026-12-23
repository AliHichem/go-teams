// Package feed follows the work log and every omp transcript under a sessions
// root. Each Poll reads only what was appended since the previous one.
package feed

import (
	"go-teams/internal/model"
	"go-teams/internal/sessions"
	"go-teams/internal/worklog"
)

// Feed is not safe for concurrent use; poll from one goroutine at a time.
type Feed struct {
	path   string
	wl     *worklog.Reader
	root   string
	events []worklog.Event
	beats  map[string]worklog.Heartbeat // latest heartbeat per agent
	trs    map[string]*transcript
	sess   []sessions.Session // transcripts seen by the last Poll
}

type transcript struct {
	r    *sessions.Reader
	recs []sessions.Record
}

func New(worklogPath, sessionsRoot string) *Feed {
	return &Feed{
		path:  worklogPath,
		wl:    worklog.NewReader(worklogPath),
		root:  sessionsRoot,
		beats: make(map[string]worklog.Heartbeat),
		trs:   make(map[string]*transcript),
	}
}

// WorklogPath is the work log file the feed reads.
func (f *Feed) WorklogPath() string {
	return f.path
}

// Heartbeats returns the latest heartbeat of each agent seen by the feed.
func (f *Feed) Heartbeats() map[string]worklog.Heartbeat {
	return f.beats
}

// Poll reads what was appended since the previous call and folds everything
// read so far into tasks. A failing source does not stop the others; the first
// error is returned alongside the tasks.
func (f *Feed) Poll() ([]*model.Task, error) {
	var first error
	keep := func(err error) {
		if first == nil {
			first = err
		}
	}

	evs, beats, err := f.wl.Next()
	keep(err)
	if f.wl.Restarted() {
		f.events = nil
		clear(f.beats)
	}
	f.events = append(f.events, evs...)
	for _, hb := range beats {
		f.beats[hb.Agent] = hb
	}

	paths, err := sessions.Discover(f.root)
	keep(err)
	sess := make([]sessions.Session, 0, len(paths))
	for _, p := range paths {
		tr := f.trs[p]
		if tr == nil {
			tr = &transcript{r: sessions.NewReader(p)}
			f.trs[p] = tr
		}
		recs, err := tr.r.Next()
		keep(err)
		if tr.r.Restarted() {
			tr.recs = nil
		}
		tr.recs = append(tr.recs, recs...)
		sess = append(sess, sessions.Session{
			Path:     p,
			Cwd:      tr.r.Cwd,
			Started:  tr.r.Started,
			Modified: tr.r.Modified,
			Last:     tr.r.Last,
			Records:  tr.recs,
		})
	}
	f.sess = sess
	return model.Build(f.events, sess), first
}

// Sessions returns the transcripts seen by the last Poll.
func (f *Feed) Sessions() []sessions.Session {
	return f.sess
}
