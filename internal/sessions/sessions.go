// Package sessions reads omp session transcripts (JSONL). Read-only.
// Only message and custom_message records are kept; all other record types are skipped.
package sessions

import (
	"encoding/json"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"time"

	"go-teams/internal/tail"
)

// Record is one conversation entry.
type Record struct {
	Time time.Time
	// Role is the message role, or the customType for custom_message records.
	Role string
	Text string
}

// Session is one transcript file.
type Session struct {
	Path    string
	Cwd     string // worktree the session ran in, from the header record
	Started time.Time
	Records []Record
}

type wire struct {
	Type       string          `json:"type"`
	Timestamp  string          `json:"timestamp"`
	Cwd        string          `json:"cwd"`
	CustomType string          `json:"customType"`
	Content    json.RawMessage `json:"content"`
	Message    *struct {
		Role    string          `json:"role"`
		Content json.RawMessage `json:"content"`
	} `json:"message"`
}

// Reader yields records appended to one transcript since the previous call.
// Cwd and Started are set once the header record has been read.
type Reader struct {
	Path    string
	Cwd     string
	Started time.Time
	t       *tail.Tailer
}

func NewReader(path string) *Reader {
	return &Reader{Path: path, t: tail.New(path)}
}

// Restarted reports whether the transcript was truncated or replaced since the
// previous call; the records from before that are no longer in the file.
func (r *Reader) Restarted() bool {
	return r.t.Restarted()
}

// Next returns the conversation records appended since the previous call.
func (r *Reader) Next() ([]Record, error) {
	lines, err := r.t.Next()
	if err != nil {
		return nil, err
	}
	var recs []Record
	for _, line := range lines {
		var w wire
		if json.Unmarshal(line, &w) != nil {
			continue
		}
		ts, _ := time.Parse(time.RFC3339, w.Timestamp)
		switch w.Type {
		case "session":
			r.Cwd = w.Cwd
			r.Started = ts
		case "message":
			if w.Message != nil {
				recs = appendRecord(recs, ts, w.Message.Role, partsText(w.Message.Content))
			}
		case "custom_message":
			var s string
			if json.Unmarshal(w.Content, &s) == nil {
				recs = appendRecord(recs, ts, w.CustomType, s)
			}
		}
	}
	return recs, nil
}

func appendRecord(recs []Record, ts time.Time, role, text string) []Record {
	if strings.TrimSpace(text) == "" {
		return recs
	}
	return append(recs, Record{Time: ts, Role: role, Text: text})
}

// partsText returns a message body: either a plain string, or the joined
// text parts of a content array. Thinking and tool-call parts are dropped.
func partsText(raw json.RawMessage) string {
	var s string
	if json.Unmarshal(raw, &s) == nil {
		return s
	}
	var parts []struct {
		Type string `json:"type"`
		Text string `json:"text"`
	}
	if json.Unmarshal(raw, &parts) != nil {
		return ""
	}
	var b strings.Builder
	for _, p := range parts {
		if p.Type != "text" {
			continue
		}
		if b.Len() > 0 {
			b.WriteByte('\n')
		}
		b.WriteString(p.Text)
	}
	return b.String()
}

// Load reads a transcript file in full.
func Load(path string) (Session, error) {
	r := NewReader(path)
	recs, err := r.Next()
	if err != nil {
		return Session{}, err
	}
	return Session{Path: path, Cwd: r.Cwd, Started: r.Started, Records: recs}, nil
}

// Discover lists transcript files under root, which holds one directory per
// worktree: root/<worktree-dir>/<timestamp>_<id>.jsonl. A missing root yields none.
func Discover(root string) ([]string, error) {
	dirs, err := os.ReadDir(root)
	if errors.Is(err, fs.ErrNotExist) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	var paths []string
	for _, d := range dirs {
		if !d.IsDir() {
			continue
		}
		files, err := os.ReadDir(filepath.Join(root, d.Name()))
		if err != nil {
			return nil, err
		}
		for _, f := range files {
			if !f.IsDir() && strings.HasSuffix(f.Name(), ".jsonl") {
				paths = append(paths, filepath.Join(root, d.Name(), f.Name()))
			}
		}
	}
	sort.Strings(paths)
	return paths, nil
}
