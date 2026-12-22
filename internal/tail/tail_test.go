package tail

import (
	"os"
	"path/filepath"
	"testing"
)

func appendFile(t *testing.T, path, s string) {
	t.Helper()
	f, err := os.OpenFile(path, os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0o644)
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	if _, err := f.WriteString(s); err != nil {
		t.Fatal(err)
	}
}

func lines(t *testing.T, tl *Tailer) []string {
	t.Helper()
	got, err := tl.Next()
	if err != nil {
		t.Fatal(err)
	}
	out := make([]string, len(got))
	for i, l := range got {
		out[i] = string(l)
	}
	return out
}

func TestNextHoldsPartialLineUntilNewline(t *testing.T) {
	path := filepath.Join(t.TempDir(), "log.jsonl")
	appendFile(t, path, "a\nb")
	tl := New(path)

	if got := lines(t, tl); len(got) != 1 || got[0] != "a" {
		t.Fatalf("first read = %q, want [a]", got)
	}
	if got := lines(t, tl); len(got) != 0 {
		t.Fatalf("read with partial line only = %q, want none", got)
	}
	appendFile(t, path, "c\nd\n")
	if got := lines(t, tl); len(got) != 2 || got[0] != "bc" || got[1] != "d" {
		t.Fatalf("after completion = %q, want [bc d]", got)
	}
	if got := lines(t, tl); len(got) != 0 {
		t.Fatalf("idle read = %q, want none", got)
	}
}

func TestNextMissingFile(t *testing.T) {
	tl := New(filepath.Join(t.TempDir(), "absent.jsonl"))
	if got := lines(t, tl); len(got) != 0 {
		t.Fatalf("missing file = %q, want none", got)
	}
}

func TestNextRestartsAfterTruncation(t *testing.T) {
	path := filepath.Join(t.TempDir(), "log.jsonl")
	appendFile(t, path, "one\ntwo\n")
	tl := New(path)
	lines(t, tl)

	if err := os.WriteFile(path, []byte("new\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if got := lines(t, tl); len(got) != 1 || got[0] != "new" {
		t.Fatalf("after truncation = %q, want [new]", got)
	}
}

func TestNextRestartsAfterReplacementByLargerFile(t *testing.T) {
	path := filepath.Join(t.TempDir(), "log.jsonl")
	appendFile(t, path, "one\n")
	tl := New(path)
	lines(t, tl)

	next := path + ".next"
	if err := os.WriteFile(next, []byte("x\ny\nz\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(next, path); err != nil {
		t.Fatal(err)
	}
	if got := lines(t, tl); len(got) != 3 || got[0] != "x" || got[2] != "z" {
		t.Fatalf("after replacement = %q, want [x y z]", got)
	}
	if !tl.Restarted() {
		t.Fatal("Restarted() = false after replacement, want true")
	}
	lines(t, tl)
	if tl.Restarted() {
		t.Fatal("Restarted() = true on an idle read, want false")
	}
}
