package launcher

import (
	"bytes"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"testing"
)

type changingSnapshotReader struct {
	source io.Reader
	change func() error
	done   bool
}

func (r *changingSnapshotReader) Read(p []byte) (int, error) {
	if r.done {
		return r.source.Read(p)
	}
	r.done = true
	n, err := r.source.Read(p[:min(len(p), 64<<10)])
	if changeErr := r.change(); changeErr != nil {
		return n, changeErr
	}
	return n, err
}

func TestSnapshotRejectsInPlaceChangeWithRestoredTime(t *testing.T) {
	root := t.TempDir()
	name := filepath.Join(root, "snapshot.dat")
	before := bytes.Repeat([]byte("A"), 128<<10)
	after := bytes.Repeat([]byte("B"), len(before))
	if err := os.WriteFile(name, before, 0o600); err != nil {
		t.Fatal(err)
	}
	info, err := os.Stat(name)
	if err != nil {
		t.Fatal(err)
	}
	writer, err := os.OpenFile(name, os.O_WRONLY, 0)
	if err != nil {
		t.Fatal(err)
	}
	defer writer.Close()
	s := startTestServer(t, root, Config{})
	s.snapshotFile = func(source io.Reader, size int64) (*bytes.Reader, string, error) {
		return snapshotFile(&changingSnapshotReader{source: source, change: func() error {
			if _, err := writer.WriteAt(after, 0); err != nil {
				return err
			}
			return os.Chtimes(name, info.ModTime(), info.ModTime())
		}}, size)
	}
	status(t, do(t, s, http.MethodGet, "snapshot.dat", nil, nil), http.StatusConflict)
}
