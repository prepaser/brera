package launcher

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"testing"
	"time"
)

func TestConditionalSnapshotWitness(t *testing.T) {
	root := t.TempDir()
	name := filepath.Join(root, "data")
	data := bytes.Repeat([]byte("0123456789abcdef"), 1024)
	if err := os.WriteFile(name, data, 0o600); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	first := do(t, s, http.MethodGet, "data", nil, nil)
	etag := first.Header.Get("ETag")
	if body := status(t, first, http.StatusOK); body != string(data) {
		t.Fatal("initial response did not match the file")
	}
	file, err := os.Open(name)
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	if s.snapshotWitnessChanged(context.Background(), file, int64(len(data)), etag) {
		t.Fatal("unchanged file was marked changed")
	}
	if s.snapshotWitnessChanged(context.Background(), file, int64(len(data)), `"unknown"`) {
		t.Fatal("unseen validator was treated as a witness")
	}
	data[len(data)/2] = 'X'
	if err := os.WriteFile(name, data, 0o600); err != nil {
		t.Fatal(err)
	}
	if !s.snapshotWitnessChanged(context.Background(), file, int64(len(data)), etag) {
		t.Fatal("changed sample was not detected")
	}
	response := do(t, s, http.MethodGet, "data", nil, map[string]string{"If-None-Match": etag})
	if body := status(t, response, http.StatusOK); body != string(data) {
		t.Fatal("changed response did not match the file")
	}
	updated := response.Header.Get("ETag")
	if updated == "" || updated == etag {
		t.Fatalf("changed ETag = %q", updated)
	}
	status(t, do(t, s, http.MethodGet, "data", nil, map[string]string{"If-None-Match": updated}), http.StatusNotModified)
}

type pausedRangeWriter struct {
	header  http.Header
	started chan struct{}
	release chan struct{}
	once    sync.Once
	body    bytes.Buffer
}

func (w *pausedRangeWriter) Header() http.Header { return w.header }
func (w *pausedRangeWriter) WriteHeader(int)     {}
func (w *pausedRangeWriter) Write(data []byte) (int, error) {
	w.once.Do(func() { close(w.started) })
	<-w.release
	return w.body.Write(data)
}

func TestSnapshotWindowPreservesRangeAndETag(t *testing.T) {
	original := bytes.Repeat([]byte("0123456789abcdef"), 100)
	snapshot, etag, err := snapshotWindowFile(bytes.NewReader(original), int64(len(original)), 500, 50)
	if err != nil {
		t.Fatal(err)
	}
	hash := sha256.Sum256(original)
	if want := `"sha256-` + hex.EncodeToString(hash[:]) + `"`; etag != want {
		t.Fatalf("ETag = %q; want %q", etag, want)
	}
	for i := range original {
		original[i] = 'x'
	}
	if _, err := snapshot.Seek(500, io.SeekStart); err != nil {
		t.Fatal(err)
	}
	data := make([]byte, 50)
	if _, err := io.ReadFull(snapshot, data); err != nil || string(data) != "456789abcdef0123456789abcdef0123456789abcdef012345" {
		t.Fatalf("range = %q, %v", data, err)
	}
	for _, source := range []string{"short", "too long"} {
		if _, _, err := snapshotWindowFile(strings.NewReader(source), 6, 0, 1); !errors.Is(err, errSnapshotChanged) {
			t.Fatalf("changed snapshot %q: %v", source, err)
		}
	}
}

func TestRangeSnapshotSurvivesConcurrentReplacement(t *testing.T) {
	root := t.TempDir()
	original := bytes.Repeat([]byte("0123456789abcdef"), 100)
	if err := os.WriteFile(filepath.Join(root, "data"), original, 0o600); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	w := &pausedRangeWriter{header: make(http.Header), started: make(chan struct{}), release: make(chan struct{})}
	defer func() {
		select {
		case <-w.release:
		default:
			close(w.release)
		}
	}()
	r := httptest.NewRequest(http.MethodGet, "/data", nil)
	r.Header.Set("Range", "bytes=700-730")
	done := make(chan struct{})
	go func() {
		s.serveFile(w, r, "data")
		close(done)
	}()
	select {
	case <-w.started:
	case <-time.After(time.Second):
		t.Fatal("range response did not start")
	}
	status(t, do(t, s, http.MethodPut, "data", strings.NewReader("replacement"), nil), http.StatusNoContent)
	close(w.release)
	select {
	case <-done:
	case <-time.After(time.Second):
		t.Fatal("range response did not finish")
	}
	if !bytes.Equal(w.body.Bytes(), original[700:731]) {
		t.Fatalf("range body = %q", w.body.Bytes())
	}
	hash := sha256.Sum256(original)
	if want := `"sha256-` + hex.EncodeToString(hash[:]) + `"`; w.header.Get("ETag") != want {
		t.Fatalf("range ETag = %q; want %q", w.header.Get("ETag"), want)
	}
}

func TestFullSnapshotRejectsInPlaceChange(t *testing.T) {
	root := t.TempDir()
	name := filepath.Join(root, "data")
	if err := os.WriteFile(name, []byte("before"), 0o600); err != nil {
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
		snapshot, etag, err := snapshotFile(source, size)
		if err != nil {
			return nil, "", err
		}
		if _, err := writer.WriteAt([]byte("after!"), 0); err != nil {
			return nil, "", err
		}
		changed := info.ModTime().Add(time.Hour)
		if err := os.Chtimes(name, changed, changed); err != nil {
			return nil, "", err
		}
		return snapshot, etag, nil
	}
	status(t, do(t, s, http.MethodGet, "data", nil, nil), http.StatusConflict)
	s.snapshotFile = nil
	if got := status(t, do(t, s, http.MethodGet, "data", nil, nil), http.StatusOK); got != "after!" {
		t.Fatalf("subsequent body = %q", got)
	}
}

func TestOptimizedFileResponsesMatchServeContent(t *testing.T) {
	root := t.TempDir()
	data := bytes.Repeat([]byte("sample file data\n"), 100)
	file := filepath.Join(root, "data")
	if err := os.WriteFile(file, data, 0o600); err != nil {
		t.Fatal(err)
	}
	info, err := os.Stat(file)
	if err != nil {
		t.Fatal(err)
	}
	hash := sha256.Sum256(data)
	etag := `"sha256-` + hex.EncodeToString(hash[:]) + `"`
	modified := info.ModTime().UTC().Format(http.TimeFormat)
	s := startTestServer(t, root, Config{})
	for _, test := range []struct {
		name, method string
		headers      map[string]string
	}{
		{"whole", http.MethodGet, nil},
		{"head", http.MethodHead, nil},
		{"head partial", http.MethodHead, map[string]string{"Range": "bytes=520-530"}},
		{"prefix", http.MethodGet, map[string]string{"Range": "bytes=0-0"}},
		{"cross prefix", http.MethodGet, map[string]string{"Range": "bytes=500-530"}},
		{"past prefix", http.MethodGet, map[string]string{"Range": "bytes=700-730"}},
		{"suffix", http.MethodGet, map[string]string{"Range": "bytes=-15"}},
		{"invalid", http.MethodGet, map[string]string{"Range": "bytes=invalid"}},
		{"no overlap", http.MethodGet, map[string]string{"Range": "bytes=999999-"}},
		{"matching ETag", http.MethodGet, map[string]string{"If-None-Match": etag}},
		{"weak matching ETag", http.MethodGet, map[string]string{"If-None-Match": "W/" + etag}},
		{"matching ETag in list", http.MethodGet, map[string]string{"If-None-Match": `"other", ` + etag}},
		{"weak matching ETag in list", http.MethodGet, map[string]string{"If-None-Match": `"other,tag", W/` + etag}},
		{"invalid ETag before match", http.MethodGet, map[string]string{"If-None-Match": `broken, ` + etag}},
		{"junk after matching ETag", http.MethodGet, map[string]string{"If-None-Match": etag + `junk`}},
		{"wildcard", http.MethodGet, map[string]string{"If-None-Match": "*"}},
		{"nonmatching ETag", http.MethodGet, map[string]string{"If-None-Match": `"old"`}},
		{"modified since", http.MethodGet, map[string]string{"If-Modified-Since": modified}},
		{"invalid none match overrides date", http.MethodGet, map[string]string{"If-None-Match": " ", "If-Modified-Since": modified}},
		{"mismatch none match overrides date", http.MethodGet, map[string]string{"If-None-Match": `"old"`, "If-Modified-Since": modified}},
		{"Unicode whitespace in ETag", http.MethodGet, map[string]string{"If-None-Match": "\u00a0" + etag + "\u00a0"}},
		{"precondition failure", http.MethodGet, map[string]string{"If-Match": `"old"`, "Range": "bytes=700-730"}},
		{"range not modified", http.MethodGet, map[string]string{"If-None-Match": etag, "Range": "bytes=700-730"}},
		{"prefix range with stale ETag", http.MethodGet, map[string]string{"If-None-Match": `"old"`, "Range": "bytes=0-99"}},
		{"later range with stale ETag", http.MethodGet, map[string]string{"If-None-Match": `"old"`, "Range": "bytes=700-730"}},
		{"full range not modified", http.MethodGet, map[string]string{"If-None-Match": etag, "Range": "bytes=0-"}},
		{"head full range", http.MethodHead, map[string]string{"Range": "bytes=0-"}},
		{"precondition precedence", http.MethodGet, map[string]string{"If-Match": `"old"`, "If-None-Match": etag}},
		{"matching preconditions", http.MethodGet, map[string]string{"If-Match": etag, "If-None-Match": "W/" + etag, "Range": "bytes=700-730"}},
		{"unmodified since failure", http.MethodGet, map[string]string{"If-Unmodified-Since": info.ModTime().Add(-time.Hour).UTC().Format(http.TimeFormat), "Range": "bytes=0-"}},
		{"if-match overrides unmodified", http.MethodGet, map[string]string{"If-Match": etag, "If-Unmodified-Since": info.ModTime().Add(-time.Hour).UTC().Format(http.TimeFormat)}},
		{"head not modified with range", http.MethodHead, map[string]string{"If-None-Match": etag, "Range": "bytes=0-"}},
		{"if range match", http.MethodGet, map[string]string{"If-Range": etag, "Range": "bytes=700-730"}},
		{"if range mismatch", http.MethodGet, map[string]string{"If-Range": `"old"`, "Range": "bytes=700-730"}},
	} {
		t.Run(test.name, func(t *testing.T) {
			r := httptest.NewRequest(test.method, "/data", nil)
			for key, value := range test.headers {
				r.Header.Set(key, value)
			}
			got := httptest.NewRecorder()
			s.serveFile(got, r, "data")
			want := httptest.NewRecorder()
			want.Header().Set("ETag", etag)
			http.ServeContent(want, r, "data", info.ModTime(), bytes.NewReader(data))
			if got.Code != want.Code || got.Body.String() != want.Body.String() {
				t.Fatalf("status/body = %d/%q; want %d/%q", got.Code, got.Body.String(), want.Code, want.Body.String())
			}
			for _, key := range []string{"Content-Type", "Content-Length", "Content-Range", "ETag", "Last-Modified", "Accept-Ranges"} {
				if actual, expected := got.Header().Get(key), want.Header().Get(key); actual != expected {
					t.Fatalf("%s = %q; want %q", key, actual, expected)
				}
			}
		})
	}
}

func TestBodylessPreconditionsUseOnlyMetadataQuota(t *testing.T) {
	root := t.TempDir()
	data := bytes.Repeat([]byte("0123456789abcdef"), (8<<20)/16)
	if err := os.WriteFile(filepath.Join(root, "large.bin"), data, 0o600); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	initial := do(t, s, http.MethodHead, "large.bin", nil, nil)
	etag := initial.Header.Get("ETag")
	initial.Body.Close()
	if !s.reserveSnapshot(maxPutSize) || !s.reserveSnapshot(maxPutSize-512) {
		t.Fatal("reserve baseline")
	}
	defer s.releaseSnapshot(maxPutSize)
	defer s.releaseSnapshot(maxPutSize - 512)
	for _, test := range []struct {
		name    string
		headers map[string]string
		status  int
	}{
		{"full range", map[string]string{"If-None-Match": etag, "Range": "bytes=0-"}, http.StatusNotModified},
		{"small range", map[string]string{"If-None-Match": etag, "Range": "bytes=0-1"}, http.StatusNotModified},
		{"nonmatching If-Match", map[string]string{"If-Match": `"old"`}, http.StatusPreconditionFailed},
		{"prefix range with stale ETag", map[string]string{"If-None-Match": `"old"`, "Range": "bytes=0-1"}, http.StatusPartialContent},
	} {
		t.Run(test.name, func(t *testing.T) {
			response := do(t, s, http.MethodGet, "large.bin", nil, test.headers)
			want := ""
			if test.status == http.StatusPartialContent {
				want = "01"
			}
			if body := status(t, response, test.status); body != want {
				t.Fatalf("body = %q; want %q", body, want)
			}
		})
	}
}

func TestMetadataAndSmallRangeAvoidFullSnapshot(t *testing.T) {
	root := t.TempDir()
	const size = 8 << 20
	data := bytes.Repeat([]byte("0123456789abcdef"), size/16)
	if err := os.WriteFile(filepath.Join(root, "large.bin"), data, 0o600); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	initial := do(t, s, http.MethodGet, "large.bin", nil, nil)
	etag := initial.Header.Get("ETag")
	if body := status(t, initial, http.StatusOK); len(body) != size {
		t.Fatalf("initial body size = %d", len(body))
	}
	for _, test := range []struct {
		name, method string
		headers      map[string]string
		status       int
		body         string
	}{
		{"head", http.MethodHead, nil, http.StatusOK, ""},
		{"not modified", http.MethodGet, map[string]string{"If-None-Match": etag}, http.StatusNotModified, ""},
		{"weak not modified", http.MethodGet, map[string]string{"If-None-Match": "W/" + etag}, http.StatusNotModified, ""},
		{"matching list", http.MethodGet, map[string]string{"If-None-Match": `"other,tag", W/` + etag}, http.StatusNotModified, ""},
		{"small range", http.MethodGet, map[string]string{"Range": "bytes=500-549"}, http.StatusPartialContent, string(data[500:550])},
		{"suffix range", http.MethodGet, map[string]string{"Range": "bytes=-3"}, http.StatusPartialContent, string(data[size-3:])},
	} {
		t.Run(test.name, func(t *testing.T) {
			runtime.GC()
			var before, after runtime.MemStats
			runtime.ReadMemStats(&before)
			response := do(t, s, test.method, "large.bin", nil, test.headers)
			body := status(t, response, test.status)
			runtime.ReadMemStats(&after)
			if body != test.body {
				t.Fatalf("body = %q; want %q", body, test.body)
			}
			if got := response.Header.Get("ETag"); got != etag {
				t.Fatalf("ETag = %q; want %q", got, etag)
			}
			allocated := after.TotalAlloc - before.TotalAlloc
			if allocated >= size/2 {
				t.Fatalf("allocated %d bytes for %d-byte file", allocated, size)
			}
			t.Logf("allocated %d bytes for %d-byte file", allocated, size)
		})
	}
	full := do(t, s, http.MethodGet, "large.bin", nil, map[string]string{"Range": "bytes=0-0", "If-Range": `"stale"`})
	if body := status(t, full, http.StatusOK); len(body) != size {
		t.Fatalf("If-Range fallback size = %d", len(body))
	}
}
