package launcher

import (
	"bytes"
	"context"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"
)

type captureGate struct {
	io.Reader
	entered chan struct{}
	release chan struct{}
	once    sync.Once
}

func (g *captureGate) Read(p []byte) (int, error) {
	g.once.Do(func() { close(g.entered); <-g.release })
	return g.Reader.Read(p)
}

func TestSnapshotCaptureAllowsUnrelatedMutation(t *testing.T) {
	dir := t.TempDir()
	original := bytes.Repeat([]byte("x"), 64<<10)
	for name, value := range map[string][]byte{"large": original, "other": []byte("old")} {
		if err := os.WriteFile(filepath.Join(dir, name), value, 0600); err != nil {
			t.Fatal(err)
		}
	}
	s := startTestServer(t, dir, Config{})
	gate := &captureGate{entered: make(chan struct{}), release: make(chan struct{})}
	release := sync.OnceFunc(func() { close(gate.release) })
	defer release()
	s.snapshotFile = func(source io.Reader, size int64) (*bytes.Reader, string, error) {
		if size == int64(len(original)) {
			gate.Reader = source
			source = gate
		}
		return snapshotFile(source, size)
	}
	capture := make(chan struct{})
	response := httptest.NewRecorder()
	go func() {
		s.serveFile(response, httptest.NewRequest(http.MethodGet, "/large", nil), "large")
		close(capture)
	}()
	select {
	case <-gate.entered:
	case <-time.After(5 * time.Second):
		t.Fatal("capture did not start")
	}
	done := make(chan error, 1)
	go func() {
		base := s.URL()[:strings.LastIndex(s.URL(), "/")+1]
		req, err := http.NewRequest(http.MethodPut, base+"other", strings.NewReader("new"))
		if err != nil {
			done <- err
			return
		}
		res, err := (&http.Client{Timeout: 3 * time.Second}).Do(req)
		if err == nil {
			res.Body.Close()
			if res.StatusCode != http.StatusNoContent {
				err = errors.New("unexpected mutation status")
			}
		}
		done <- err
	}()
	select {
	case err := <-done:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("unrelated mutation blocked")
	}
	release()
	select {
	case <-capture:
	case <-time.After(5 * time.Second):
		t.Fatal("capture did not finish")
	}
	if !bytes.Equal(response.Body.Bytes(), original) {
		t.Fatal("snapshot changed")
	}
	if got, err := os.ReadFile(filepath.Join(dir, "other")); err != nil || string(got) != "new" {
		t.Fatalf("other file = %q, %v", got, err)
	}
}

type cancelCaptureReader struct {
	cancel context.CancelFunc
	reads  int
}

func (r *cancelCaptureReader) Read(p []byte) (int, error) {
	r.reads++
	clear(p)
	r.cancel()
	return len(p), nil
}
func TestSnapshotCaptureStopsBetweenReads(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	source := &cancelCaptureReader{cancel: cancel}
	_, _, err := snapshotFile(snapshotReader{context: ctx, source: source}, 256<<10)
	if !errors.Is(err, context.Canceled) || source.reads != 1 {
		t.Fatalf("capture reads=%d err=%v", source.reads, err)
	}
}
