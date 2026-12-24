// Package feed follows the work log, every omp transcript under a sessions
// root, and the omp sessions running now. Each Poll reads only what was
// appended since the previous one.
package feed

import (
	"go-teams/internal/discover"
	"go-teams/internal/model"
	"go-teams/internal/sessions"
	"go-teams/internal/worklog"
)

// Feed is not safe for concurrent use; poll from one goroutine at a time.
type Feed struct {
	path     string
	wl       *worklog.Reader
	root     string
	procRoot string
	events   []worklog.Event
	beats    map[string]worklog.Heartbeat // latest heartbeat per agent
	trs      map[string]*transcript
	sess     []sessions.Session // transcripts under root seen by the last Poll
	live     []LiveSession      // omp processes seen by the last Poll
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

// New follows the work log at worklogPath, the transcripts under sessionsRoot
// and the omp processes under /proc.
func New(worklogPath, sessionsRoot string) *Feed {
	return &Feed{
		path:     worklogPath,
		wl:       worklog.NewReader(worklogPath),
		root:     sessionsRoot,
		procRoot: "/proc",
		beats:    make(map[string]worklog.Heartbeat),
		trs:      make(map[string]*transcript),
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
	procs, err := discover.Scan(f.procRoot)
	keep(err)

	// Each transcript is read once, whether the sessions root or a live process names it.
	cur := make(map[string]sessions.Session, len(paths)+len(procs))
	read := func(p string) {
		if _, ok := cur[p]; ok {
			return
		}
		s, err := f.readTranscript(p)
		keep(err)
		cur[p] = s
	}
	for _, p := range paths {
		read(p)
	}
	for _, pr := range procs {
		if pr.Path != "" {
			read(pr.Path)
		}
	}
	for p := range f.trs {
		if _, ok := cur[p]; !ok {
			delete(f.trs, p)
		}
	}

	sess := make([]sessions.Session, 0, len(paths))
	for _, p := range paths {
		sess = append(sess, cur[p])
	}
	f.sess = sess

	f.live = make([]LiveSession, 0, len(procs))
	for _, pr := range procs {
		ls := LiveSession{Process: pr}
		if pr.Path != "" {
			ls.Session = cur[pr.Path]
		}
		f.live = append(f.live, ls)
	}
	return model.Build(f.events, sess), first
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
		Cwd:      tr.r.Cwd,
		Started:  tr.r.Started,
		Modified: tr.r.Modified,
		Last:     tr.r.Last,
		Records:  tr.recs,
	}, err
}

// Sessions returns the transcripts under the sessions root seen by the last Poll.
func (f *Feed) Sessions() []sessions.Session {
	return f.sess
}

// Live returns the omp processes seen by the last Poll, sorted by PID.
func (f *Feed) Live() []LiveSession {
	return f.live
}
