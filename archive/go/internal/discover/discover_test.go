package discover

import (
	"fmt"
	"os"
	"path/filepath"
	"reflect"
	"strconv"
	"strings"
	"testing"
)

// fakeProc writes /proc/<pid> with the given argv and cwd under root.
func fakeProc(t *testing.T, root string, pid int, argv []string, cwd string) {
	t.Helper()
	dir := filepath.Join(root, strconv.Itoa(pid))
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	if argv != nil {
		raw := strings.Join(argv, "\x00") + "\x00"
		if err := os.WriteFile(filepath.Join(dir, "cmdline"), []byte(raw), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	if cwd != "" {
		if err := os.Symlink(cwd, filepath.Join(dir, "cwd")); err != nil {
			t.Fatal(err)
		}
	}
}

func TestScanFindsSessionsWithTranscriptPaths(t *testing.T) {
	root := t.TempDir()
	const omp = "/home/agent/.local/share/mise/installs/oh-my-pi/latest/omp"
	fakeProc(t, root, 237760, []string{omp, "--restore", "/s/david/a.jsonl"}, "/app/david")
	fakeProc(t, root, 109020, []string{omp, "--restore=/s/mveek/b.jsonl"}, "/app/mveek")
	fakeProc(t, root, 239518, []string{"omp"}, "/app/jon")

	got, err := Scan(root, "")
	if err != nil {
		t.Fatal(err)
	}
	want := []Process{
		{PID: 109020, Cwd: "/app/mveek", Path: "/s/mveek/b.jsonl"},
		{PID: 237760, Cwd: "/app/david", Path: "/s/david/a.jsonl"},
		{PID: 239518, Cwd: "/app/jon", Path: ""},
	}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("Scan = %+v, want %+v", got, want)
	}
}

func TestScanSkipsNonSessionsAndVanishedProcesses(t *testing.T) {
	root := t.TempDir()
	const omp = "/home/agent/.local/share/mise/installs/oh-my-pi/19.8.12/omp"
	fakeProc(t, root, 1956, []string{omp, "__omp_worker_daemon"}, "/")
	fakeProc(t, root, 492786, []string{omp, "__omp_worker_mnemopi_embed"}, "/")
	fakeProc(t, root, 1000, []string{"/usr/bin/bash", "-l"}, "/app")
	fakeProc(t, root, 1001, nil, "/app")       // exited: no cmdline
	fakeProc(t, root, 1002, []string{omp}, "") // no cwd link
	if err := os.WriteFile(filepath.Join(root, "self"), nil, 0o644); err != nil {
		t.Fatal(err)
	}

	got, err := Scan(root, "")
	if err != nil {
		t.Fatal(err)
	}
	if len(got) != 0 {
		t.Fatalf("Scan = %+v, want no sessions", got)
	}
}

// writeStat gives the process at root/<pid> a stat file whose tty_nr is ttyNr.
func writeStat(t *testing.T, root string, pid, ttyNr int) {
	t.Helper()
	raw := fmt.Sprintf("%d (omp) S 1 1 1 %d -1\n", pid, ttyNr)
	if err := os.WriteFile(filepath.Join(root, strconv.Itoa(pid), "stat"), []byte(raw), 0o644); err != nil {
		t.Fatal(err)
	}
}

func TestScanPrefersTerminalMapOverArgv(t *testing.T) {
	root := t.TempDir()
	termDir := t.TempDir()
	const omp = "/home/agent/.local/share/mise/installs/oh-my-pi/latest/omp"
	// The session started in argv was replaced in-process: the map on pts 19 names the new one.
	fakeProc(t, root, 497341, []string{omp, "--restore", "/s/old.jsonl"}, "/app/go-teams")
	writeStat(t, root, 497341, 0x8813) // major 136, minor 19
	// No stat file: no pts, so argv is the only source.
	fakeProc(t, root, 1000, []string{omp, "--restore", "/s/argv.jsonl"}, "/app/x")
	// Line 1 is the cwd, line 2 the transcript.
	if err := os.WriteFile(filepath.Join(termDir, "pts-19"), []byte("/app/go-teams\n/s/new.jsonl\n"), 0o644); err != nil {
		t.Fatal(err)
	}

	got, err := Scan(root, termDir)
	if err != nil {
		t.Fatal(err)
	}
	want := []Process{
		{PID: 1000, Cwd: "/app/x", Path: "/s/argv.jsonl"},
		{PID: 497341, Cwd: "/app/go-teams", Path: "/s/new.jsonl"},
	}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("Scan = %+v, want %+v", got, want)
	}
}

func TestScanMissingProcRootIsError(t *testing.T) {
	if _, err := Scan(filepath.Join(t.TempDir(), "absent"), ""); err == nil {
		t.Fatal("Scan of a missing proc root returned no error")
	}
}
