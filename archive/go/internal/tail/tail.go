// Package tail yields complete lines appended to a file, each line once.
package tail

import (
	"bytes"
	"errors"
	"io"
	"io/fs"
	"os"
	"time"
)

// Tailer tracks a byte offset into a file. A trailing partial line is held
// back until its newline arrives. If the file shrinks or is replaced by another
// file at the same path, reading restarts at 0. Replacement is detected by
// file identity (os.SameFile), so a replacement of any size is caught. Known
// limit: if the filesystem reuses the old file's inode for the new file, the
// replacement is missed.
type Tailer struct {
	path      string
	off       int64
	id        os.FileInfo // file read last; nil before the first read
	restarted bool
}

func New(path string) *Tailer {
	return &Tailer{path: path}
}

// Restarted reports whether the last Next started over at offset 0 because the
// file was truncated or replaced after earlier reads.
func (t *Tailer) Restarted() bool {
	return t.restarted
}

// ModTime returns the modification time of the file read last; zero before the first read.
func (t *Tailer) ModTime() time.Time {
	if t.id == nil {
		return time.Time{}
	}
	return t.id.ModTime()
}

// Next returns the complete lines appended since the previous call.
// A missing file yields no lines and no error.
func (t *Tailer) Next() ([][]byte, error) {
	t.restarted = false
	f, err := os.Open(t.path)
	if errors.Is(err, fs.ErrNotExist) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	defer f.Close()

	st, err := f.Stat()
	if err != nil {
		return nil, err
	}
	if t.off > 0 && (st.Size() < t.off || !os.SameFile(t.id, st)) {
		t.off = 0
		t.restarted = true
	}
	t.id = st
	if _, err := f.Seek(t.off, io.SeekStart); err != nil {
		return nil, err
	}
	buf, err := io.ReadAll(f)
	if err != nil {
		return nil, err
	}
	end := bytes.LastIndexByte(buf, '\n')
	if end < 0 {
		return nil, nil
	}
	t.off += int64(end + 1)
	return bytes.Split(buf[:end], []byte{'\n'}), nil
}
