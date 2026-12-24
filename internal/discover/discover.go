// Package discover finds running omp sessions by scanning the process table.
// A session is an omp process. Its transcript is the one omp writes now, from
// omp's terminal map. The --restore path in argv is only the fallback: a
// process that starts a new session keeps its launch argv. A process with
// neither is reported with an empty Path. Read-only.
package discover

import (
	"bytes"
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
	Path string // transcript the process writes; empty when none is known
}

// ptsMajor is the device major of Linux pseudo-terminals (/dev/pts/N).
const ptsMajor = 136

// Scan lists the omp sessions under procRoot (normally /proc), sorted by PID.
// termDir is omp's terminal-to-transcript map (normally
// ~/.omp/agent/terminal-sessions); "" disables it. Processes that exit or belong
// to another user during the scan are skipped.
func Scan(procRoot, termDir string) ([]Process, error) {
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
		out = append(out, Process{PID: pid, Cwd: cwd, Path: transcriptPath(dir, termDir, args)})
	}
	sort.Slice(out, func(i, j int) bool { return out[i].PID < out[j].PID })
	return out, nil
}

// transcriptPath returns the transcript the process at procDir writes. omp
// rewrites terminal-sessions/pts-<n> when a session starts, so the map names the
// current transcript even after a new session replaced the one in argv.
// Without a map entry it falls back to --restore, or "" when there is none.
func transcriptPath(procDir, termDir string, args []string) string {
	if n, ok := ptsNumber(procDir); ok {
		if p := terminalTranscript(termDir, n); p != "" {
			return p
		}
	}
	return restorePath(args)
}

// ptsNumber returns the pseudo-terminal number of the process at procDir, from
// the tty_nr field of its stat file. It is false when the process has no pts.
func ptsNumber(procDir string) (int, bool) {
	raw, err := os.ReadFile(filepath.Join(procDir, "stat"))
	if err != nil {
		return 0, false
	}
	// comm is in parentheses and may contain spaces or ')'; fields follow the last one.
	i := bytes.LastIndexByte(raw, ')')
	if i < 0 {
		return 0, false
	}
	f := strings.Fields(string(raw[i+1:]))
	if len(f) < 5 { // state, ppid, pgrp, session, tty_nr
		return 0, false
	}
	dev, err := strconv.Atoi(f[4])
	if err != nil {
		return 0, false
	}
	// Linux new_encode_dev layout.
	major := (dev >> 8) & 0xfff
	minor := (dev & 0xff) | ((dev >> 12) & 0xfff00)
	if major != ptsMajor {
		return 0, false
	}
	return minor, true
}

// terminalTranscript returns the transcript on line 2 of termDir/pts-<n>, or ""
// when there is no such file. Line 1 is the cwd.
func terminalTranscript(termDir string, n int) string {
	if termDir == "" {
		return ""
	}
	raw, err := os.ReadFile(filepath.Join(termDir, "pts-"+strconv.Itoa(n)))
	if err != nil {
		return ""
	}
	lines := strings.Split(string(raw), "\n")
	if len(lines) < 2 {
		return ""
	}
	p := strings.TrimSpace(lines[1])
	if !filepath.IsAbs(p) {
		return ""
	}
	return p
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
