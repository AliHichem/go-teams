// Package tail yields complete lines appended to a file, each line once.
package tail

import (
	"bytes"
	"errors"
	"io"
	"io/fs"
	"os"
)

// Tailer tracks a byte offset into a file. A trailing partial line is held
// back until its newline arrives. If the file shrinks, reading restarts at 0.
type Tailer struct {
	path string
	off  int64
}

func New(path string) *Tailer {
	return &Tailer{path: path}
}

// Next returns the complete lines appended since the previous call.
// A missing file yields no lines and no error.
func (t *Tailer) Next() ([][]byte, error) {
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
	if st.Size() < t.off {
		t.off = 0
	}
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
