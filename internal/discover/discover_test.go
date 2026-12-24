package discover

import (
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

	got, err := Scan(root)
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

	got, err := Scan(root)
	if err != nil {
		t.Fatal(err)
	}
	if len(got) != 0 {
		t.Fatalf("Scan = %+v, want no sessions", got)
	}
}

func TestScanMissingProcRootIsError(t *testing.T) {
	if _, err := Scan(filepath.Join(t.TempDir(), "absent")); err == nil {
		t.Fatal("Scan of a missing proc root returned no error")
	}
}
