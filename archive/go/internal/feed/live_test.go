package feed

import (
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
)

// fakeProc writes /proc/<pid> with argv and cwd under root.
func fakeProc(t *testing.T, root string, pid int, argv []string, cwd string) string {
	t.Helper()
	dir := filepath.Join(root, strconv.Itoa(pid))
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	raw := strings.Join(argv, "\x00") + "\x00"
	if err := os.WriteFile(filepath.Join(dir, "cmdline"), []byte(raw), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(cwd, filepath.Join(dir, "cwd")); err != nil {
		t.Fatal(err)
	}
	return dir
}

func appendFile(t *testing.T, path, s string) {
	t.Helper()
	f, err := os.OpenFile(path, os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0o644)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	if _, err := f.WriteString(s); err != nil {
		t.Fatal(err)
	}
}

func TestLiveSessionsAppearAndExitBetweenPolls(t *testing.T) {
	dir := t.TempDir()
	proc := filepath.Join(dir, "proc")
	if err := os.Mkdir(proc, 0o755); err != nil {
		t.Fatal(err)
	}
	transcript := filepath.Join(dir, "t.jsonl")
	appendFile(t, transcript, `{"type":"session","timestamp":"2026-12-22T21:46:17.755Z","cwd":"/app/x/lili"}`+"\n")
	appendFile(t, transcript, `{"type":"message","timestamp":"2026-12-22T21:47:00Z","message":{"role":"user","content":"hello"}}`+"\n")

	f := New()
	f.procRoot = proc

	if err := f.Poll(); err != nil {
		t.Fatal(err)
	}
	if n := len(f.Live()); n != 0 {
		t.Fatalf("no processes yet: Live() has %d entries", n)
	}

	withSession := fakeProc(t, proc, 4242, []string{"omp", "--restore", transcript}, "/app/x/lili")
	fakeProc(t, proc, 4343, []string{"omp"}, "/app/x/bare")
	fakeProc(t, proc, 4444, []string{"python3", "x.py"}, "/app/x/other")

	if err := f.Poll(); err != nil {
		t.Fatal(err)
	}
	live := f.Live()
	if len(live) != 2 {
		t.Fatalf("Live() = %+v, want the two omp processes", live)
	}
	if live[0].PID != 4242 || live[0].Path != transcript {
		t.Fatalf("first live session = %+v", live[0])
	}
	if got := len(live[0].Session.Records); got != 1 {
		t.Fatalf("transcript records = %d, want 1", got)
	}
	if live[1].PID != 4343 || live[1].Path != "" || live[1].Session.Path != "" {
		t.Fatalf("bare omp = %+v, want no transcript", live[1])
	}

	appendFile(t, transcript, `{"type":"message","timestamp":"2026-12-22T21:48:00Z","message":{"role":"assistant","content":"world"}}`+"\n")
	if err := f.Poll(); err != nil {
		t.Fatal(err)
	}
	if got := len(f.Live()[0].Session.Records); got != 2 {
		t.Fatalf("after append: transcript records = %d, want 2", got)
	}

	if err := os.RemoveAll(withSession); err != nil {
		t.Fatal(err)
	}
	if err := f.Poll(); err != nil {
		t.Fatal(err)
	}
	live = f.Live()
	if len(live) != 1 || live[0].PID != 4343 {
		t.Fatalf("after exit: Live() = %+v, want only the bare omp", live)
	}
}
