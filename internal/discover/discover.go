// Package discover finds running omp sessions by scanning the process table.
// A session is an omp process. Its transcript is the path given to --restore in
// its argv; a process without one is reported with an empty Path. Read-only.
package discover

import (
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
)

// Process is one running omp session.
type Process struct {
	PID  int
	Cwd  string // working directory of the process
	Path string // transcript path from --restore; empty when the argv has none
}

// Scan lists the omp sessions under procRoot (normally /proc), sorted by PID.
// Processes that exit or belong to another user during the scan are skipped.
func Scan(procRoot string) ([]Process, error) {
	entries, err := os.ReadDir(procRoot)
	if err != nil {
		return nil, err
	}
	var out []Process
	for _, e := range entries {
		pid, err := strconv.Atoi(e.Name())
		if err != nil || !e.IsDir() {
			continue
		}
		dir := filepath.Join(procRoot, e.Name())
		raw, err := os.ReadFile(filepath.Join(dir, "cmdline"))
		if skip(err) {
			continue
		}
		if err != nil {
			return nil, err
		}
		args := splitArgs(raw)
		if !isSession(args) {
			continue
		}
		cwd, err := os.Readlink(filepath.Join(dir, "cwd"))
		if skip(err) {
			continue
		}
		if err != nil {
			return nil, err
		}
		out = append(out, Process{PID: pid, Cwd: cwd, Path: restorePath(args)})
	}
	sort.Slice(out, func(i, j int) bool { return out[i].PID < out[j].PID })
	return out, nil
}

// skip reports whether a /proc read failed only because the process went away
// or is not ours to read.
func skip(err error) bool {
	return errors.Is(err, fs.ErrNotExist) || errors.Is(err, fs.ErrPermission)
}

// splitArgs splits a /proc/<pid>/cmdline buffer, which is NUL-terminated per argument.
func splitArgs(raw []byte) []string {
	s := strings.TrimSuffix(string(raw), "\x00")
	if s == "" {
		return nil
	}
	return strings.Split(s, "\x00")
}

// isSession reports whether argv is an omp session. Internal workers started
// as `omp __omp_*` are not sessions.
func isSession(args []string) bool {
	if len(args) == 0 || filepath.Base(args[0]) != "omp" {
		return false
	}
	return len(args) < 2 || !strings.HasPrefix(args[1], "__omp_")
}

// restorePath returns the transcript named by --restore, in either the
// `--restore <path>` or `--restore=<path>` form, or "" when there is none.
func restorePath(args []string) string {
	for i, a := range args {
		if a == "--restore" && i+1 < len(args) {
			return args[i+1]
		}
		if v, ok := strings.CutPrefix(a, "--restore="); ok {
			return v
		}
	}
	return ""
}
