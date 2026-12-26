package launcher

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"net/http"
	"net/http/httptest"
	"os"
	"path"
	"path/filepath"
	"reflect"
	"strings"
	"sync"
	"testing"
	"testing/synctest"
	"time"
)

const (
	testGameFile           = "game.erb"
	testSecretLog          = "SECRET.LOG"
	testOldFile            = "old.txt"
	testNewFile            = "new.txt"
	testMoveSource         = "from.txt"
	testMoveDestination    = "to.txt"
	testSaveFile           = "save.txt"
	testHiddenLog          = "hidden.log"
	testFileLink           = "file-link"
	symlinkUnavailableFmt  = "symlink unavailable: %v"
	startupRecoveryTimeout = 10 * time.Second
)

type blockingResponseWriter struct {
	header  http.Header
	started chan struct{}
	release chan struct{}
	once    sync.Once
}

func newBlockingResponseWriter() *blockingResponseWriter {
	return &blockingResponseWriter{
		header:  make(http.Header),
		started: make(chan struct{}),
		release: make(chan struct{}),
	}
}

func (w *blockingResponseWriter) Header() http.Header { return w.header }
func (w *blockingResponseWriter) WriteHeader(int)     {}
func (w *blockingResponseWriter) Write(data []byte) (int, error) {
	w.once.Do(func() { close(w.started) })
	<-w.release
	return len(data), nil
}

func startTestServer(t *testing.T, root string, cfg Config) *Server {
	t.Helper()
	cfg.Root = root
	if len(cfg.HTML) == 0 {
		cfg.HTML = []byte("<!doctype html><body>player</body>")
	}
	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)
	s, err := Start(ctx, cfg)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = s.Close() })
	return s
}

func do(t *testing.T, s *Server, method, name string, body io.Reader, headers map[string]string) *http.Response {
	t.Helper()
	req, err := http.NewRequest(method, s.URL()[:strings.LastIndex(s.URL(), "/")+1]+name, body)
	if err != nil {
		t.Fatal(err)
	}
	for key, value := range headers {
		req.Header.Set(key, value)
	}
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	return resp
}

func status(t *testing.T, resp *http.Response, want int) string {
	t.Helper()
	defer resp.Body.Close()
	body, err := io.ReadAll(resp.Body)
	if err != nil {
		t.Fatal(err)
	}
	if resp.StatusCode != want {
		t.Fatalf("status = %d, want %d: %s", resp.StatusCode, want, body)
	}
	return string(body)
}

func TestPlayerHostTokenAndReservedFiles(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, testGameFile), []byte("game"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, "brera"), []byte("private"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, "PLAYER.HTML"), []byte("shadow"), 0o644); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{Reserved: []string{"brera"}})

	body := status(t, do(t, s, http.MethodGet, playerPage, nil, nil), http.StatusOK)
	if body != "<!doctype html><body>player</body>" {
		t.Fatalf("player HTML changed: %s", body)
	}
	if body := status(t, do(t, s, http.MethodGet, "PLAYER.HTML", nil, nil), http.StatusOK); body != "<!doctype html><body>player</body>" {
		t.Fatalf("case-folded player HTML changed: %s", body)
	}
	if got := status(t, do(t, s, http.MethodGet, testGameFile, nil, nil), http.StatusOK); got != "game" {
		t.Fatalf("GET = %q", got)
	}
	status(t, do(t, s, http.MethodGet, "brera", nil, nil), http.StatusNotFound)
	status(t, do(t, s, http.MethodGet, "wrong", nil, nil), http.StatusNotFound)

	req := httptest.NewRequest(http.MethodGet, s.base+testGameFile, nil)
	req.Host = "localhost:1"
	result := httptest.NewRecorder()
	s.serveHTTP(result, req)
	if result.Code != http.StatusMisdirectedRequest {
		t.Fatalf("Host status = %d", result.Code)
	}
}

func TestStaticOnlyServesNoFiles(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, testGameFile), []byte("game"), 0o644); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{StaticOnly: true})
	status(t, do(t, s, http.MethodGet, playerPage, nil, nil), http.StatusOK)
	status(t, do(t, s, http.MethodGet, testGameFile, nil, nil), http.StatusNotFound)
	status(t, do(t, s, http.MethodPut, testNewFile, strings.NewReader("new"), nil), http.StatusNotFound)
	if _, err := os.Stat(filepath.Join(root, testNewFile)); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("static server wrote game root: %v", err)
	}
}

func TestStaticOnlyDoesNotRequireRoot(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)
	s, err := Start(ctx, Config{StaticOnly: true, HTML: []byte("<body>player</body>")})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = s.Close() })
	status(t, do(t, s, http.MethodGet, playerPage, nil, nil), http.StatusOK)
	status(t, do(t, s, http.MethodGet, "anything", nil, nil), http.StatusNotFound)
	status(t, do(t, s, http.MethodGet, "go.mod", nil, nil), http.StatusNotFound)
}

func TestStartRejectsCanceledContext(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	_, err := Start(ctx, Config{StaticOnly: true, HTML: []byte("<body>player</body>")})
	if !errors.Is(err, context.Canceled) {
		t.Fatalf("Start error = %v, want context canceled", err)
	}
}

func TestAllowedOriginCORS(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, testGameFile), []byte("game"), 0o644); err != nil {
		t.Fatal(err)
	}
	const origin = "http://desktop.local"
	s := startTestServer(t, root, Config{AllowedOrigin: origin})
	get := do(t, s, http.MethodGet, testGameFile, nil, map[string]string{"Origin": origin})
	if got := get.Header.Get("Access-Control-Allow-Origin"); got != origin {
		t.Fatalf("Access-Control-Allow-Origin = %q, want %q", got, origin)
	}
	if got := get.Header.Get("Vary"); got != "Origin" {
		t.Fatalf("Vary = %q, want Origin", got)
	}
	if got := get.Header.Get("Access-Control-Expose-Headers"); got != corsExposeHeaders {
		t.Fatalf("Access-Control-Expose-Headers = %q, want %q", got, corsExposeHeaders)
	}
	status(t, get, http.StatusOK)

	preflight := do(t, s, http.MethodOptions, testGameFile, nil, map[string]string{"Origin": origin})
	if got := preflight.Header.Get("Access-Control-Allow-Origin"); got != origin {
		t.Fatalf("preflight Access-Control-Allow-Origin = %q, want %q", got, origin)
	}
	if got := preflight.Header.Get("Access-Control-Allow-Methods"); got != corsMethods {
		t.Fatalf("Access-Control-Allow-Methods = %q, want %q", got, corsMethods)
	}
	if got := preflight.Header.Get("Access-Control-Allow-Headers"); got != corsHeaders {
		t.Fatalf("Access-Control-Allow-Headers = %q, want %q", got, corsHeaders)
	}
	if !strings.Contains(preflight.Header.Get("Access-Control-Allow-Headers"), headerIfNoneMatch) {
		t.Fatalf("preflight does not allow %s", headerIfNoneMatch)
	}
	status(t, preflight, http.StatusNoContent)

	status(t, do(t, s, http.MethodGet, testGameFile, nil, map[string]string{"Origin": "http://wrong.local"}), http.StatusForbidden)
	status(t, do(t, s, http.MethodOptions, testGameFile, nil, map[string]string{"Origin": "http://wrong.local"}), http.StatusForbidden)
}

func TestSameOriginCORS(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, testGameFile), []byte("game"), 0o644); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	origin := "http://" + s.host
	get := do(t, s, http.MethodGet, testGameFile, nil, map[string]string{"Origin": origin})
	if got := get.Header.Get("Access-Control-Allow-Origin"); got != origin {
		t.Fatalf("Access-Control-Allow-Origin = %q, want %q", got, origin)
	}
	status(t, get, http.StatusOK)
	propfind := do(t, s, methodPropfind, "", nil, map[string]string{"Origin": origin, "Depth": "0"})
	if got := propfind.Header.Get("Access-Control-Allow-Origin"); got != origin {
		t.Fatalf("PROPFIND Access-Control-Allow-Origin = %q, want %q", got, origin)
	}
	status(t, propfind, http.StatusMultiStatus)
	for _, other := range []string{"http://wrong.local", "http://127.0.0.1:1", "null"} {
		status(t, do(t, s, http.MethodGet, testGameFile, nil, map[string]string{"Origin": other}), http.StatusForbidden)
		status(t, do(t, s, methodPropfind, "", nil, map[string]string{"Origin": other, "Depth": "0"}), http.StatusForbidden)
	}
}

func TestInvalidAllowedOriginIsRejected(t *testing.T) {
	_, err := Start(context.Background(), Config{Root: t.TempDir(), HTML: []byte("<body></body>"), AllowedOrigin: "desktop.local"})
	if err == nil {
		t.Fatal("Start accepted an invalid allowed origin")
	}
}

func TestReservedBasenamesHideOnlyRootFiles(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, testSecretLog), []byte("private"), 0o644); err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{"dir", "parent"} {
		if err := os.Mkdir(filepath.Join(root, name), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	s := startTestServer(t, root, Config{Reserved: []string{"secret.log"}})
	base := s.URL()[:strings.LastIndex(s.URL(), "/")+1]

	status(t, do(t, s, http.MethodGet, testSecretLog, nil, nil), http.StatusNotFound)
	status(t, do(t, s, http.MethodPut, "dir/SeCrEt.LoG", strings.NewReader("x"), nil), http.StatusCreated)
	if got := status(t, do(t, s, http.MethodGet, "dir/SeCrEt.LoG", nil, nil), http.StatusOK); got != "x" {
		t.Fatalf("nested reserved basename = %q", got)
	}
	status(t, do(t, s, methodMove, testSecretLog, nil, map[string]string{"Destination": base + "moved"}), http.StatusNotFound)
	status(t, do(t, s, methodMove, "dir", nil, map[string]string{"Destination": base + "parent/" + testSecretLog}), http.StatusCreated)
	body := status(t, do(t, s, methodPropfind, "", nil, map[string]string{"Depth": "1"}), http.StatusMultiStatus)
	if strings.Contains(body, testSecretLog) {
		t.Fatalf("reserved case variant leaked into PROPFIND: %s", body)
	}
}

func TestReservedFileAliasesAreHidden(t *testing.T) {
	root := t.TempDir()
	const reserved = "Brera Player.log"
	const alias = "player-log-alias"
	if err := os.WriteFile(filepath.Join(root, reserved), []byte("private"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Link(filepath.Join(root, reserved), filepath.Join(root, alias)); err != nil {
		t.Skipf("hard links unavailable: %v", err)
	}
	s := startTestServer(t, root, Config{Reserved: []string{reserved}})

	status(t, do(t, s, http.MethodGet, alias, nil, nil), http.StatusNotFound)
	status(t, do(t, s, http.MethodPut, alias, strings.NewReader("changed"), nil), http.StatusNotFound)
	if got, err := os.ReadFile(filepath.Join(root, reserved)); err != nil || string(got) != "private" {
		t.Fatalf("reserved file = %q, %v", got, err)
	}
}

func TestNestedReservedFileAliasesAreHidden(t *testing.T) {
	root := t.TempDir()
	const reserved = "Brera Player.log"
	if err := os.WriteFile(filepath.Join(root, reserved), []byte("private"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(filepath.Join(root, "public"), 0o755); err != nil {
		t.Fatal(err)
	}
	alias := filepath.Join(root, "public", "player.log")
	if err := os.Link(filepath.Join(root, reserved), alias); err != nil {
		t.Skipf("hard links unavailable: %v", err)
	}
	s := startTestServer(t, root, Config{Reserved: []string{reserved}})
	for _, method := range []string{http.MethodGet, http.MethodHead} {
		status(t, do(t, s, method, "public/player.log", nil, nil), http.StatusNotFound)
	}
	status(t, do(t, s, methodPropfind, "public/player.log", nil, map[string]string{"Depth": "0"}), http.StatusNotFound)
	body := status(t, do(t, s, methodPropfind, "public", nil, map[string]string{"Depth": "1"}), http.StatusMultiStatus)
	if strings.Contains(body, "player.log") {
		t.Fatalf("nested reserved alias leaked into PROPFIND: %s", body)
	}
}

func TestReservedFileSymlinkAliasesAreHidden(t *testing.T) {
	root := t.TempDir()
	const reserved = "Brera Player.log"
	const alias = "player-log-symlink"
	if err := os.WriteFile(filepath.Join(root, reserved), []byte("private"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(reserved, filepath.Join(root, alias)); err != nil {
		t.Skipf(symlinkUnavailableFmt, err)
	}
	s := startTestServer(t, root, Config{Reserved: []string{reserved}})

	status(t, do(t, s, http.MethodGet, alias, nil, nil), http.StatusNotFound)
	status(t, do(t, s, http.MethodPut, alias, strings.NewReader("changed"), nil), http.StatusNotFound)
	if got, err := os.ReadFile(filepath.Join(root, reserved)); err != nil || string(got) != "private" {
		t.Fatalf("reserved file = %q, %v", got, err)
	}
}

func TestReservedUnicodeCaseVariantsAreHidden(t *testing.T) {
	root := t.TempDir()
	const reserved = "Ä-player.log"
	const variant = "ä-player.log"
	if err := os.WriteFile(filepath.Join(root, reserved), []byte("private"), 0o600); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{Reserved: []string{reserved}})

	status(t, do(t, s, http.MethodPut, variant, strings.NewReader("changed"), nil), http.StatusNotFound)
	if got, err := os.ReadFile(filepath.Join(root, reserved)); err != nil || string(got) != "private" {
		t.Fatalf("reserved file = %q, %v", got, err)
	}
	if variantInfo, err := os.Stat(filepath.Join(root, variant)); err == nil {
		reservedInfo, statErr := os.Stat(filepath.Join(root, reserved))
		if statErr != nil || !os.SameFile(variantInfo, reservedInfo) {
			t.Fatalf("reserved case variant was created: %v", statErr)
		}
	} else if !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("stat case variant: %v", err)
	}
}

func TestWebDAVFileLifecycleAndConditionalWrite(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, testOldFile), []byte("old"), 0o644); err != nil {
		t.Fatal(err)
	}
	initialInfo, err := os.Stat(filepath.Join(root, testOldFile))
	if err != nil {
		t.Fatal(err)
	}
	initialMode := initialInfo.Mode().Perm()
	s := startTestServer(t, root, Config{})

	get := do(t, s, http.MethodGet, testOldFile, nil, nil)
	etag := get.Header.Get("ETag")
	if etag == "" || !strings.HasPrefix(etag, `"sha256-`) {
		t.Fatalf("unexpected ETag %q", etag)
	}
	status(t, get, http.StatusOK)
	head := do(t, s, http.MethodHead, testOldFile, nil, nil)
	if head.Header.Get("ETag") != etag {
		t.Fatalf("HEAD ETag = %q, want %q", head.Header.Get("ETag"), etag)
	}
	status(t, head, http.StatusOK)

	put := do(t, s, http.MethodPut, testOldFile, strings.NewReader("new"), map[string]string{headerIfMatch: etag})
	newETag := put.Header.Get("ETag")
	status(t, put, http.StatusNoContent)
	if newETag == "" || newETag == etag {
		t.Fatalf("PUT ETag = %q", newETag)
	}
	info, err := os.Stat(filepath.Join(root, testOldFile))
	if err != nil {
		t.Fatal(err)
	}
	if got := info.Mode().Perm(); got != initialMode {
		t.Fatalf("replacement mode = %04o, want %04o", got, initialMode)
	}
	status(t, do(t, s, http.MethodPut, testOldFile, strings.NewReader("stale"), map[string]string{headerIfMatch: etag}), http.StatusPreconditionFailed)
	if got := status(t, do(t, s, http.MethodGet, testOldFile, nil, nil), http.StatusOK); got != "new" {
		t.Fatalf("conditional PUT changed file to %q", got)
	}
	status(t, do(t, s, http.MethodPut, testOldFile, strings.NewReader("star"), map[string]string{headerIfMatch: "*"}), http.StatusNoContent)
	status(t, do(t, s, http.MethodPut, "missing.txt", strings.NewReader("no"), map[string]string{headerIfMatch: "*"}), http.StatusPreconditionFailed)

	status(t, do(t, s, "MKCOL", "save", nil, nil), http.StatusCreated)
	status(t, do(t, s, http.MethodPut, "save/data.sav", strings.NewReader("save"), nil), http.StatusCreated)
	from := s.URL()[:strings.LastIndex(s.URL(), "/")+1]
	status(t, do(t, s, "MOVE", "save/data.sav", nil, map[string]string{"Destination": from + "save/data2.sav", "Overwrite": "F"}), http.StatusCreated)
	status(t, do(t, s, http.MethodDelete, "save/data2.sav", nil, nil), http.StatusNoContent)
	status(t, do(t, s, http.MethodDelete, "save", nil, nil), http.StatusNoContent)
}

func TestFileSnapshotKeepsETagAndBodyImmutable(t *testing.T) {
	root := t.TempDir()
	path := filepath.Join(root, "source.txt")
	if err := os.WriteFile(path, []byte("before"), 0o600); err != nil {
		t.Fatal(err)
	}
	source, err := os.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	snapshot, etag, err := snapshotFile(source, int64(len("before")))
	source.Close()
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte("after"), 0o600); err != nil {
		t.Fatal(err)
	}
	data, err := io.ReadAll(snapshot)
	if err != nil || string(data) != "before" {
		t.Fatalf("snapshot body = %q, %v", data, err)
	}
	hash := sha256.Sum256(data)
	wantETag := `"sha256-` + hex.EncodeToString(hash[:]) + `"`
	if etag != wantETag {
		t.Fatalf("snapshot ETag = %q; want %q", etag, wantETag)
	}
	if _, _, err := snapshotFile(strings.NewReader("ignored"), maxPutSize+1); !errors.Is(err, errSnapshotTooLarge) {
		t.Fatalf("oversized snapshot error = %v", err)
	}
	for name, source := range map[string]string{"grew": "before-after", "shrank": "short"} {
		if _, _, err := snapshotFile(strings.NewReader(source), int64(len("before"))); !errors.Is(err, errSnapshotChanged) {
			t.Fatalf("%s snapshot error = %v", name, err)
		}
	}
}

func TestServeFileRejectsSnapshotLengthChange(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "file.txt"), []byte("old"), 0o600); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	s.snapshotFile = func(io.Reader, int64) (*bytes.Reader, string, error) {
		return snapshotFile(strings.NewReader("grew"), 3)
	}
	status(t, do(t, s, http.MethodGet, "file.txt", nil, nil), http.StatusConflict)
	s.snapshotMu.Lock()
	defer s.snapshotMu.Unlock()
	if s.snapshotUsed != 0 {
		t.Fatalf("failed snapshot reservation leak = %d", s.snapshotUsed)
	}
}

func TestFileSnapshotRejectsOversizedFile(t *testing.T) {
	root := t.TempDir()
	name := filepath.Join(root, "oversized.sav")
	file, err := os.Create(name)
	if err != nil {
		t.Fatal(err)
	}
	if err := file.Truncate(maxPutSize + 1); err != nil {
		file.Close()
		t.Skipf("sparse files unavailable: %v", err)
	}
	if err := file.Close(); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	for _, method := range []string{http.MethodGet, http.MethodHead} {
		status(t, do(t, s, method, "oversized.sav", nil, nil), http.StatusRequestEntityTooLarge)
	}
}

func TestReadResponsesReleaseFilesystemLockBeforeNetworkWrite(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "file.txt"), []byte("body"), 0o600); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	for name, invoke := range map[string]func(http.ResponseWriter){
		"get": func(w http.ResponseWriter) {
			s.serveFile(w, httptest.NewRequest(http.MethodGet, "/file.txt", nil), "file.txt")
		},
		"propfind": func(w http.ResponseWriter) {
			r := httptest.NewRequest(methodPropfind, "/", nil)
			r.Header.Set("Depth", "1")
			s.propfind(w, r, ".")
		},
	} {
		t.Run(name, func(t *testing.T) {
			writer := newBlockingResponseWriter()
			done := make(chan struct{})
			go func() {
				invoke(writer)
				close(done)
			}()
			select {
			case <-writer.started:
			case <-time.After(time.Second):
				t.Fatal("response did not start writing")
			}
			locked := make(chan struct{})
			go func() {
				s.mu.Lock()
				close(locked)
				s.mu.Unlock()
			}()
			select {
			case <-locked:
			case <-time.After(time.Second):
				close(writer.release)
				t.Fatal("network write retained filesystem lock")
			}
			close(writer.release)
			select {
			case <-done:
			case <-time.After(time.Second):
				t.Fatal("response did not finish")
			}
		})
	}
}

func TestSnapshotMemoryReservationsAreAggregateBounded(t *testing.T) {
	s := &Server{}
	first := s.reserveSnapshot(maxPutSize)
	second := s.reserveSnapshot(maxPutSize)
	if !first || !second {
		t.Fatal("valid snapshot reservations were rejected")
	}
	if s.reserveSnapshot(1) {
		t.Fatal("snapshot aggregate budget was exceeded")
	}
	s.releaseSnapshot(maxPutSize)
	if !s.reserveSnapshot(1) {
		t.Fatal("released snapshot capacity was not reusable")
	}
	s.releaseSnapshot(maxPutSize)
	s.releaseSnapshot(1)
	if s.snapshotUsed != 0 {
		t.Fatalf("snapshot reservation leak = %d", s.snapshotUsed)
	}
}

func TestWebDAVConditionalCreateCollectionAndDelete(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, testOldFile), []byte("old"), 0o644); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	get := do(t, s, http.MethodGet, testOldFile, nil, nil)
	etag := get.Header.Get("ETag")
	status(t, get, http.StatusOK)

	status(t, do(t, s, http.MethodPut, testNewFile, strings.NewReader("new"), map[string]string{headerIfNoneMatch: "*"}), http.StatusCreated)
	status(t, do(t, s, http.MethodPut, testNewFile, strings.NewReader("replace"), map[string]string{headerIfNoneMatch: "*"}), http.StatusPreconditionFailed)
	if got := status(t, do(t, s, http.MethodGet, testNewFile, nil, nil), http.StatusOK); got != "new" {
		t.Fatalf("If-None-Match replaced file with %q", got)
	}
	status(t, do(t, s, http.MethodPut, testOldFile, strings.NewReader("replace"), map[string]string{headerIfNoneMatch: etag}), http.StatusPreconditionFailed)
	status(t, do(t, s, http.MethodPut, testOldFile, strings.NewReader("replace"), map[string]string{headerIfNoneMatch: `"other"`}), http.StatusNoContent)

	status(t, do(t, s, methodMkcol, "save", nil, map[string]string{headerIfNoneMatch: "*"}), http.StatusCreated)
	status(t, do(t, s, methodMkcol, "save", nil, map[string]string{headerIfNoneMatch: "*"}), http.StatusPreconditionFailed)
	status(t, do(t, s, methodMkcol, "missing", nil, map[string]string{headerIfMatch: "*"}), http.StatusPreconditionFailed)
	status(t, do(t, s, http.MethodPut, "save/data.sav", strings.NewReader("save"), nil), http.StatusCreated)
	status(t, do(t, s, http.MethodDelete, testNewFile, nil, map[string]string{headerIfNoneMatch: "*"}), http.StatusPreconditionFailed)
	if got := status(t, do(t, s, http.MethodGet, testNewFile, nil, nil), http.StatusOK); got != "new" {
		t.Fatalf("If-None-Match deleted file with %q", got)
	}
	status(t, do(t, s, http.MethodDelete, testOldFile, nil, map[string]string{headerIfMatch: etag}), http.StatusPreconditionFailed)
	current := do(t, s, http.MethodGet, testOldFile, nil, nil)
	currentETag := current.Header.Get("ETag")
	status(t, current, http.StatusOK)
	status(t, do(t, s, http.MethodDelete, testOldFile, nil, map[string]string{headerIfMatch: currentETag}), http.StatusNoContent)
	status(t, do(t, s, http.MethodDelete, "save", nil, map[string]string{headerIfMatch: "*"}), http.StatusNoContent)
	if _, err := os.Stat(filepath.Join(root, "save")); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("recursive DELETE left collection: %v", err)
	}
}

func TestFilePreconditionsSkipUnneededETagHashes(t *testing.T) {
	const etag = `"sha256-current"`
	for _, test := range []struct {
		name        string
		ifMatch     string
		ifNoneMatch string
		wantMatch   bool
		wantHashes  int
	}{
		{name: "unconditional", wantMatch: true},
		{name: "if-match-wildcard", ifMatch: "*", wantMatch: true},
		{name: "if-none-wildcard", ifNoneMatch: "*", wantMatch: false},
		{name: "exact", ifMatch: etag, wantMatch: true, wantHashes: 1},
	} {
		t.Run(test.name, func(t *testing.T) {
			hashes := 0
			gotETag, matches, err := evaluateFilePrecondition(test.ifMatch, test.ifNoneMatch, func() (string, error) {
				hashes++
				return etag, nil
			})
			if err != nil || matches != test.wantMatch || hashes != test.wantHashes {
				t.Fatalf("precondition = %q, %t, %v, hashes %d", gotETag, matches, err, hashes)
			}
		})
	}
}

func TestWeakIfNoneMatchPreventsPut(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, testSaveFile), []byte("old"), 0o644); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	get := do(t, s, http.MethodGet, testSaveFile, nil, nil)
	etag := get.Header.Get("ETag")
	status(t, get, http.StatusOK)
	status(t, do(t, s, http.MethodPut, testSaveFile, strings.NewReader("new"), map[string]string{headerIfNoneMatch: "W/" + etag}), http.StatusPreconditionFailed)
	if got := status(t, do(t, s, http.MethodGet, testSaveFile, nil, nil), http.StatusOK); got != "old" {
		t.Fatalf("weak If-None-Match replaced file with %q", got)
	}
}

func TestMkcolRejectsRequestBody(t *testing.T) {
	s := startTestServer(t, t.TempDir(), Config{})
	status(t, do(t, s, methodMkcol, "body", strings.NewReader("<properties/>"), nil), http.StatusUnsupportedMediaType)
	request := httptest.NewRequest(methodMkcol, s.base+"chunked", http.NoBody)
	request.Host = s.host
	request.ContentLength = -1
	result := httptest.NewRecorder()
	s.serveHTTP(result, request)
	if result.Code != http.StatusUnsupportedMediaType {
		t.Fatalf("chunked MKCOL status = %d", result.Code)
	}
	for _, name := range []string{"body", "chunked"} {
		if _, err := os.Stat(filepath.Join(s.root.Name(), name)); !errors.Is(err, fs.ErrNotExist) {
			t.Fatalf("MKCOL body created %s: %v", name, err)
		}
	}
}

func TestMoveHonorsSourcePreconditions(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "source.txt"), []byte("source"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(filepath.Join(root, "source-dir"), 0o755); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	base := s.URL()[:strings.LastIndex(s.URL(), "/")+1]
	status(t, do(t, s, methodMove, "source.txt", nil, map[string]string{
		"Destination":     base + "moved.txt",
		headerIfNoneMatch: "*",
	}), http.StatusPreconditionFailed)
	status(t, do(t, s, methodMove, "source-dir", nil, map[string]string{
		"Destination": base + "moved-dir",
		headerIfMatch: `"stale"`,
	}), http.StatusPreconditionFailed)
	status(t, do(t, s, methodMove, "source-dir", nil, map[string]string{
		"Destination": base + "moved-dir",
		headerIfMatch: "*",
	}), http.StatusCreated)
	if got := status(t, do(t, s, http.MethodGet, "source.txt", nil, nil), http.StatusOK); got != "source" {
		t.Fatalf("failed conditional MOVE changed source: %q", got)
	}
}

func TestMoveRejectsSameInodeHardlinkDestination(t *testing.T) {
	root := t.TempDir()
	source := filepath.Join(root, "source.txt")
	destination := filepath.Join(root, "destination.txt")
	if err := os.WriteFile(source, []byte("source"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Link(source, destination); err != nil {
		t.Skipf("hard links unavailable: %v", err)
	}
	s := startTestServer(t, root, Config{})
	base := s.URL()[:strings.LastIndex(s.URL(), "/")+1]
	status(t, do(t, s, methodMove, "source.txt", nil, map[string]string{
		"Destination": base + "destination.txt",
		"Overwrite":   "T",
	}), http.StatusForbidden)
	for _, name := range []string{"source.txt", "destination.txt"} {
		data, err := os.ReadFile(filepath.Join(root, name))
		if err != nil || string(data) != "source" {
			t.Fatalf("rejected hardlink MOVE changed %s: %q, %v", name, data, err)
		}
	}
}

func TestMoveRejectsMaliciousDestinationAndOverwritesUnderLock(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, testMoveSource), []byte("from"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, testMoveDestination), []byte("to"), 0o644); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	status(t, do(t, s, "MOVE", testMoveSource, nil, map[string]string{"Destination": "http://evil.invalid/file"}), http.StatusBadRequest)
	if got := status(t, do(t, s, http.MethodGet, testMoveSource, nil, nil), http.StatusOK); got != "from" {
		t.Fatalf("malicious MOVE changed source to %q", got)
	}
	base := s.URL()[:strings.LastIndex(s.URL(), "/")+1]
	for _, destination := range []string{playerPage, sessionPage, ".brera-delete-trap.tmp", ".brera-backup-trap.tmp", "BRERA_RECOVERY_payload", "BRERA_RECOVERY_payload.meta"} {
		status(t, do(t, s, methodMove, testMoveSource, nil, map[string]string{"Destination": base + destination}), http.StatusBadRequest)
		if got := status(t, do(t, s, http.MethodGet, testMoveSource, nil, nil), http.StatusOK); got != "from" {
			t.Fatalf("MOVE to %q changed source to %q", destination, got)
		}
	}
	status(t, do(t, s, "MOVE", testMoveSource, nil, map[string]string{"Destination": base + testMoveDestination, "Overwrite": "T"}), http.StatusNoContent)
	status(t, do(t, s, http.MethodGet, testMoveSource, nil, nil), http.StatusNotFound)
	if got := status(t, do(t, s, http.MethodGet, testMoveDestination, nil, nil), http.StatusOK); got != "from" {
		t.Fatalf("MOVE overwrite target = %q", got)
	}
}

func TestMoveOverwritePreservesDestinationMode(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, testMoveSource), []byte("from"), 0o600); err != nil {
		t.Fatal(err)
	}
	destination := filepath.Join(root, testMoveDestination)
	if err := os.WriteFile(destination, []byte("to"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Chmod(destination, 0o640); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	base := s.URL()[:strings.LastIndex(s.URL(), "/")+1]
	status(t, do(t, s, methodMove, testMoveSource, nil, map[string]string{"Destination": base + testMoveDestination}), http.StatusNoContent)
	info, err := os.Stat(destination)
	if err != nil {
		t.Fatal(err)
	}
	if got := info.Mode().Perm(); got != 0o640 {
		t.Fatalf("MOVE overwrite mode = %04o, want 0640", got)
	}

	if err := os.WriteFile(filepath.Join(root, testNewFile), []byte("new"), 0o600); err != nil {
		t.Fatal(err)
	}
	status(t, do(t, s, methodMove, testNewFile, nil, map[string]string{"Destination": base + "created.txt"}), http.StatusCreated)
	info, err = os.Stat(filepath.Join(root, "created.txt"))
	if err != nil {
		t.Fatal(err)
	}
	if got := info.Mode().Perm(); got != 0o600 {
		t.Fatalf("MOVE create mode = %04o, want 0600", got)
	}
}

func TestMovePreservingModeReportsRollbackFailure(t *testing.T) {
	moveErr := errors.New("move failed")
	rollbackErr := errors.New("rollback failed")
	source := deleteTestInfo{id: "source", mode: 0o600}
	destination := deleteTestInfo{id: "destination", mode: 0o644}
	var modes []fs.FileMode
	err := moveWithPreservedMode("source", "destination", source, destination, true, func(name string, mode fs.FileMode) error {
		if name != "source" {
			t.Fatalf("chmod name = %q", name)
		}
		modes = append(modes, mode)
		if len(modes) == 2 {
			return rollbackErr
		}
		return nil
	}, func() error { return moveErr })
	if !errors.Is(err, moveErr) || !errors.Is(err, rollbackErr) {
		t.Fatalf("move error = %v", err)
	}
	if want := []fs.FileMode{0o644, 0o600}; !reflect.DeepEqual(modes, want) {
		t.Fatalf("chmod modes = %#v, want %#v", modes, want)
	}
}

func TestReplaceUsingBackupIgnoresCleanupFailureAfterSuccess(t *testing.T) {
	var renames [][2]string
	cleanupErr := errors.New("cleanup failed")
	err := replaceUsingBackup("source", "destination", "backup", errors.New("initial rename failed"), func(old, new string) error {
		renames = append(renames, [2]string{old, new})
		return nil
	}, func(name string) error {
		if name != "backup" {
			t.Fatalf("cleanup name = %q", name)
		}
		return cleanupErr
	})
	if err != nil {
		t.Fatalf("successful replacement reported cleanup error: %v", err)
	}
	want := [][2]string{{"destination", "backup"}, {"source", "destination"}}
	if !reflect.DeepEqual(renames, want) {
		t.Fatalf("renames = %#v, want %#v", renames, want)
	}
}

func TestPutDurabilityOrder(t *testing.T) {
	var fileCalls []string
	file := &orderedPutFile{calls: &fileCalls}
	if err := writePutFile(file, strings.NewReader("save")); err != nil {
		t.Fatal(err)
	}
	if want := []string{"write", "sync", "close"}; !reflect.DeepEqual(fileCalls, want) {
		t.Fatalf("file calls = %#v, want %#v", fileCalls, want)
	}

	var publishCalls []string
	err := publishPut("temp", "save/data.sav", true, putPublishOps{
		preserveMode: func(source, destination string, exists bool) error {
			publishCalls = append(publishCalls, fmt.Sprintf("mode:%s:%s:%t", source, destination, exists))
			return nil
		},
		replace: func(source, destination string, exists bool) error {
			publishCalls = append(publishCalls, fmt.Sprintf("replace:%s:%s:%t", source, destination, exists))
			return nil
		},
		syncParent: func(destination string) error {
			publishCalls = append(publishCalls, "sync:"+destination)
			return nil
		},
	})
	if err != nil {
		t.Fatal(err)
	}
	want := []string{"mode:temp:save/data.sav:true", "replace:temp:save/data.sav:true", "sync:save/data.sav"}
	if !reflect.DeepEqual(publishCalls, want) {
		t.Fatalf("publish calls = %#v, want %#v", publishCalls, want)
	}
}

func TestSyncMutationParentsSyncsDestinationAndDistinctSource(t *testing.T) {
	var calls []string
	syncParent := func(name string) error {
		calls = append(calls, name)
		return nil
	}
	if err := syncMutationParents(syncParent, "save/source.sav", "other/destination.sav"); err != nil {
		t.Fatal(err)
	}
	if want := []string{"other/destination.sav", "save/source.sav"}; !reflect.DeepEqual(calls, want) {
		t.Fatalf("sync calls = %#v, want %#v", calls, want)
	}

	calls = nil
	if err := syncMutationParents(syncParent, "save/source.sav", "save/destination.sav"); err != nil {
		t.Fatal(err)
	}
	if want := []string{"save/destination.sav"}; !reflect.DeepEqual(calls, want) {
		t.Fatalf("same-parent sync calls = %#v, want %#v", calls, want)
	}
}

func TestSyncMutationParentsReportsBothParentErrors(t *testing.T) {
	first := errors.New("destination sync failed")
	second := errors.New("source sync failed")
	var calls []string
	err := syncMutationParents(func(name string) error {
		calls = append(calls, name)
		if name == "other/destination.sav" {
			return first
		}
		return second
	}, "save/source.sav", "other/destination.sav")
	if !errors.Is(err, first) || !errors.Is(err, second) {
		t.Fatalf("sync error = %v, want both errors", err)
	}
	if want := []string{"other/destination.sav", "save/source.sav"}; !reflect.DeepEqual(calls, want) {
		t.Fatalf("sync calls = %#v, want %#v", calls, want)
	}
}

type orderedPutFile struct {
	calls *[]string
}

func (f *orderedPutFile) Write(p []byte) (int, error) {
	*f.calls = append(*f.calls, "write")
	return len(p), nil
}

func (f *orderedPutFile) Sync() error {
	*f.calls = append(*f.calls, "sync")
	return nil
}

func (f *orderedPutFile) Close() error {
	*f.calls = append(*f.calls, "close")
	return nil
}

func TestSlowPutDoesNotBlockConcurrentRead(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, testGameFile), []byte("game"), 0o644); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	reader, writer := io.Pipe()
	putRequest := httptest.NewRequest(http.MethodPut, s.base+testSaveFile, reader)
	putRequest.Host = s.host
	putResult := httptest.NewRecorder()
	putDone := make(chan struct{})
	go func() {
		s.serveHTTP(putResult, putRequest)
		close(putDone)
	}()
	if _, err := writer.Write([]byte("partial")); err != nil {
		t.Fatal(err)
	}

	getRequest := httptest.NewRequest(http.MethodGet, s.base+testGameFile, nil)
	getRequest.Host = s.host
	getResult := httptest.NewRecorder()
	getDone := make(chan struct{})
	go func() {
		s.serveHTTP(getResult, getRequest)
		close(getDone)
	}()
	select {
	case <-getDone:
	case <-time.After(time.Second):
		_ = writer.Close()
		t.Fatal("slow PUT blocked a concurrent read")
	}
	if getResult.Code != http.StatusOK || getResult.Body.String() != "game" {
		t.Fatalf("concurrent GET = %d %q", getResult.Code, getResult.Body.String())
	}
	if err := writer.Close(); err != nil {
		t.Fatal(err)
	}
	select {
	case <-putDone:
	case <-time.After(time.Second):
		t.Fatal("PUT did not finish after its body closed")
	}
	if putResult.Code != http.StatusCreated {
		t.Fatalf("PUT status = %d", putResult.Code)
	}
}

func TestPutCleansTempAfterUploadDirectoryMoves(t *testing.T) {
	root := t.TempDir()
	if err := os.Mkdir(filepath.Join(root, "save"), 0o755); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	reader, writer := io.Pipe()
	request := httptest.NewRequest(http.MethodPut, s.base+"save/data.sav", reader)
	request.Host = s.host
	result := httptest.NewRecorder()
	done := make(chan struct{})
	go func() {
		s.serveHTTP(result, request)
		close(done)
	}()
	if _, err := writer.Write([]byte("partial")); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(filepath.Join(root, "save"), filepath.Join(root, "moved")); err != nil {
		t.Fatal(err)
	}
	if err := writer.Close(); err != nil {
		t.Fatal(err)
	}
	select {
	case <-done:
	case <-time.After(time.Second):
		t.Fatal("PUT did not finish after its directory moved")
	}
	if result.Code < 400 {
		t.Fatalf("PUT status = %d after upload directory moved", result.Code)
	}
	entries, err := os.ReadDir(filepath.Join(root, "moved"))
	if err != nil {
		t.Fatal(err)
	}
	for _, entry := range entries {
		if isPutTempName(entry.Name()) {
			t.Fatalf("orphaned PUT temp remains: %s", entry.Name())
		}
	}
}

func TestConditionalPutPreservesExternalUpdateDuringUpload(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, testSaveFile), []byte("before"), 0o644); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	get := do(t, s, http.MethodGet, testSaveFile, nil, nil)
	etag := get.Header.Get("ETag")
	status(t, get, http.StatusOK)

	reader, writer := io.Pipe()
	req := httptest.NewRequest(http.MethodPut, s.base+testSaveFile, reader)
	req.Host = s.host
	req.Header.Set(headerIfMatch, etag)
	result := httptest.NewRecorder()
	done := make(chan struct{})
	go func() {
		s.serveHTTP(result, req)
		close(done)
	}()
	if _, err := writer.Write([]byte("upload")); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, testSaveFile), []byte("external"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := writer.Close(); err != nil {
		t.Fatal(err)
	}
	select {
	case <-done:
	case <-time.After(time.Second):
		t.Fatal("conditional PUT did not complete")
	}
	if result.Code != http.StatusPreconditionFailed {
		t.Fatalf("conditional PUT status = %d", result.Code)
	}
	data, err := os.ReadFile(filepath.Join(root, testSaveFile))
	if err != nil {
		t.Fatal(err)
	}
	if string(data) != "external" {
		t.Fatalf("external update was overwritten: %q", data)
	}
}

func TestConditionalPutPreservesExternalCreateDuringUpload(t *testing.T) {
	root := t.TempDir()
	s := startTestServer(t, root, Config{})
	reader, writer := io.Pipe()
	req := httptest.NewRequest(http.MethodPut, s.base+testSaveFile, reader)
	req.Host = s.host
	req.Header.Set(headerIfNoneMatch, "*")
	result := httptest.NewRecorder()
	done := make(chan struct{})
	go func() {
		s.serveHTTP(result, req)
		close(done)
	}()
	if _, err := writer.Write([]byte("upload")); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, testSaveFile), []byte("external"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := writer.Close(); err != nil {
		t.Fatal(err)
	}
	select {
	case <-done:
	case <-time.After(time.Second):
		t.Fatal("conditional PUT did not complete")
	}
	if result.Code != http.StatusPreconditionFailed {
		t.Fatalf("conditional PUT status = %d", result.Code)
	}
	data, err := os.ReadFile(filepath.Join(root, testSaveFile))
	if err != nil {
		t.Fatal(err)
	}
	if string(data) != "external" {
		t.Fatalf("external create was overwritten: %q", data)
	}
}

func TestRecursiveDeleteRejectsUnsafeChildren(t *testing.T) {
	root := t.TempDir()
	outside := filepath.Join(t.TempDir(), "outside.txt")
	if err := os.WriteFile(outside, []byte("outside"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(filepath.Join(root, "save"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, "save", "safe.txt"), []byte("safe"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, filepath.Join(root, "save", "outside-link")); err != nil {
		t.Skipf(symlinkUnavailableFmt, err)
	}
	s := startTestServer(t, root, Config{})
	status(t, do(t, s, http.MethodDelete, "save", nil, nil), http.StatusForbidden)
	if got, err := os.ReadFile(filepath.Join(root, "save", "safe.txt")); err != nil || string(got) != "safe" {
		t.Fatalf("unsafe recursive DELETE changed safe child: %q, %v", got, err)
	}
	if got, err := os.ReadFile(outside); err != nil || string(got) != "outside" {
		t.Fatalf("unsafe recursive DELETE changed outside file: %q, %v", got, err)
	}
}

func TestPrivateDeleteQuarantineIsNotServed(t *testing.T) {
	root := t.TempDir()
	names := []string{".brera-delete-private.tmp", ".brera-delete-private.tmp.lease", ".brera-backup-private.tmp", ".brera-retained-private.tmp"}
	for _, name := range names {
		if err := os.WriteFile(filepath.Join(root, name), []byte("private"), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	s := startTestServer(t, root, Config{})
	for _, name := range names {
		status(t, do(t, s, http.MethodGet, name, nil, nil), http.StatusNotFound)
	}
	body := status(t, do(t, s, methodPropfind, "", nil, map[string]string{"Depth": "1"}), http.StatusMultiStatus)
	for _, name := range names {
		if strings.Contains(body, name) {
			t.Fatalf("private temporary leaked into PROPFIND: %s", body)
		}
	}
}

func TestPrivateArtifactHardlinkAliasIsNotServed(t *testing.T) {
	root := t.TempDir()
	private := filepath.Join(root, ".brera-put-00000000000000000000000000000031.tmp")
	public := filepath.Join(root, "public")
	alias := filepath.Join(public, "alias.txt")
	if err := os.Mkdir(public, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(private, []byte("private"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Link(private, alias); err != nil {
		t.Skipf("hard links unavailable: %v", err)
	}
	s := startTestServer(t, root, Config{})
	for _, method := range []string{http.MethodGet, http.MethodHead} {
		status(t, do(t, s, method, "public/alias.txt", nil, nil), http.StatusForbidden)
	}
	status(t, do(t, s, methodPropfind, "public/alias.txt", nil, map[string]string{"Depth": "0"}), http.StatusForbidden)
	body := status(t, do(t, s, methodPropfind, "public", nil, map[string]string{"Depth": "1"}), http.StatusMultiStatus)
	if strings.Contains(body, "alias.txt") {
		t.Fatalf("private hardlink alias leaked into PROPFIND: %s", body)
	}
}

func TestPublicHardlinksRemainServed(t *testing.T) {
	root := t.TempDir()
	first := filepath.Join(root, "first.txt")
	if err := os.WriteFile(first, []byte("public"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Link(first, filepath.Join(root, "second.txt")); err != nil {
		t.Skipf("hard links unavailable: %v", err)
	}
	s := startTestServer(t, root, Config{})
	for _, name := range []string{"first.txt", "second.txt"} {
		if body := status(t, do(t, s, http.MethodGet, name, nil, nil), http.StatusOK); body != "public" {
			t.Fatalf("GET %s = %q", name, body)
		}
		status(t, do(t, s, methodPropfind, name, nil, map[string]string{"Depth": "0"}), http.StatusMultiStatus)
	}
}

func TestPrivateNamespacesFoldASCII(t *testing.T) {
	for _, name := range []string{
		".BRERA-DELETE-00000000000000000000000000000001.TMP",
		".BRERA-DELETE-00000000000000000000000000000001.TMP.LEASE",
		".BRERA-BACKUP-00000000000000000000000000000001.TMP",
		".BRERA-RETAINED-00000000000000000000000000000001.TMP",
		".BRERA-GENERATOR",
	} {
		if !isPrivatePath(name) {
			t.Fatalf("private path %q was not folded", name)
		}
	}
	if !isOwnedDeleteQuarantineName(".BRERA-DELETE-00000000000000000000000000000001.TMP") {
		t.Fatal("owned delete quarantine was not folded")
	}
	if !isPrivateArtifactName(".BRERA-DELETE-00000000000000000000000000000001.TMP") {
		t.Fatal("strict private artifact was not folded")
	}
	if isPrivateArtifactName(".BRERA-DELETE-private.TMP") || !isPrivateNamespaceName(".BRERA-DELETE-private.TMP") {
		t.Fatal("broad private namespace did not remain separate from strict artifacts")
	}
	if isPrivateArtifactName(".brera-generator") {
		t.Fatal("generator namespace must not be treated as a cleanup artifact")
	}
	if !isVirtualPath("PLAYER.HTML") || !isVirtualPath("_SESSION") {
		t.Fatal("virtual paths were not folded")
	}
}

func TestGeneratorJournalNamespaceIsPrivate(t *testing.T) {
	root := t.TempDir()
	directory := filepath.Join(root, ".brera-generator")
	if err := os.Mkdir(directory, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(directory, "journal.json"), []byte("journal"), 0o600); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	for _, method := range []string{http.MethodGet, http.MethodPut, http.MethodDelete} {
		status(t, do(t, s, method, ".brera-generator/journal.json", nil, nil), http.StatusNotFound)
	}
	body := status(t, do(t, s, methodPropfind, "", nil, map[string]string{"Depth": "1"}), http.StatusMultiStatus)
	if strings.Contains(body, ".brera-generator") {
		t.Fatalf("generator namespace in directory listing: %s", body)
	}
}

func TestDeleteQuarantineCleanupPreservesUnsafeTree(t *testing.T) {
	root := t.TempDir()
	safe := ".brera-delete-00000000000000000000000000000001.tmp"
	unsafe := ".brera-delete-00000000000000000000000000000002.tmp"
	forged := ".brera-delete-00000000000000000000000000000006.tmp"
	leased := ".brera-delete-00000000000000000000000000000004.tmp"
	retainedLease := ".brera-delete-00000000000000000000000000000005.tmp"
	orphanLease := ".brera-delete-00000000000000000000000000000007.tmp"
	retainedOrphanLease := ".brera-delete-00000000000000000000000000000008.tmp"
	retained := ".brera-retained-safe.tmp"
	userFile := ".brera-delete-important.tmp"
	outside := filepath.Join(t.TempDir(), "outside")
	if err := os.WriteFile(filepath.Join(root, safe), []byte("safe"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, deleteLeaseName(safe)), []byte("active 0"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, forged), []byte("forged"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, retained), []byte("retained"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, userFile), []byte("user"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, leased), []byte("leased"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, deleteLeaseName(leased)), []byte("active 9223372036854775807"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, retainedLease), []byte("retain lease"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, deleteLeaseName(retainedLease)), []byte("retained"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, deleteLeaseName(orphanLease)), []byte("active 0"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, deleteLeaseName(retainedOrphanLease)), []byte("retained"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(outside, []byte("outside"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, filepath.Join(root, unsafe)); err != nil {
		t.Skipf(symlinkUnavailableFmt, err)
	}
	s := startTestServer(t, root, Config{})
	status(t, do(t, s, http.MethodDelete, "initial-missing", nil, nil), http.StatusNotFound)
	assertRetainedData(t, root, safe, "safe")
	assertRetainedData(t, root, forged, "forged")
	if got, err := os.ReadFile(filepath.Join(root, retained)); err != nil || string(got) != "retained" {
		t.Fatalf("retained quarantine was changed: %q, %v", got, err)
	}
	if got, err := os.ReadFile(filepath.Join(root, userFile)); err != nil || string(got) != "user" {
		t.Fatalf("user file resembling a quarantine was changed: %q, %v", got, err)
	}
	if got, err := os.ReadFile(filepath.Join(root, leased)); err != nil || string(got) != "leased" {
		t.Fatalf("active quarantine was changed: %q, %v", got, err)
	}
	assertRetainedData(t, root, retainedLease, "retain lease")
	if info, err := os.Lstat(filepath.Join(root, unsafe)); err != nil || info.Mode()&os.ModeSymlink == 0 {
		t.Fatalf("unsafe stale quarantine was changed: %v, %v", info, err)
	}
	if got, err := os.ReadFile(outside); err != nil || string(got) != "outside" {
		t.Fatalf("unsafe quarantine changed outside file: %q, %v", got, err)
	}
	for _, lease := range []string{deleteLeaseName(orphanLease), deleteLeaseName(retainedOrphanLease)} {
		if err := os.Chtimes(filepath.Join(root, lease), time.Now().Add(-standaloneLeaseGrace-time.Hour), time.Now().Add(-standaloneLeaseGrace-time.Hour)); err != nil {
			t.Fatal(err)
		}
	}

	requestRetry := ".brera-delete-00000000000000000000000000000003.tmp"
	if err := os.WriteFile(filepath.Join(root, requestRetry), []byte("retry"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, deleteLeaseName(requestRetry)), []byte("active 0"), 0o600); err != nil {
		t.Fatal(err)
	}
	status(t, do(t, s, http.MethodDelete, "missing", nil, nil), http.StatusNotFound)
	assertRetainedData(t, root, requestRetry, "retry")
	for _, lease := range []string{deleteLeaseName(orphanLease), deleteLeaseName(retainedOrphanLease)} {
		waitForRemoval(t, filepath.Join(root, lease))
	}
	if err := os.WriteFile(filepath.Join(root, deleteLeaseName(leased)), []byte("active 0"), 0o600); err != nil {
		t.Fatal(err)
	}
	status(t, do(t, s, http.MethodDelete, "still-missing", nil, nil), http.StatusNotFound)
	assertRetainedData(t, root, leased, "leased")
}

func waitForRemoval(t *testing.T, path string) {
	t.Helper()
	deadline := time.Now().Add(3 * time.Second)
	for {
		_, err := os.Lstat(path)
		if errors.Is(err, fs.ErrNotExist) {
			return
		}
		if err != nil || time.Now().After(deadline) {
			t.Fatalf("cleanup did not remove %q: %v", path, err)
		}
		time.Sleep(time.Millisecond)
	}
}

func assertRetainedData(t *testing.T, root, quarantine, want string) {
	t.Helper()
	waitForRemoval(t, filepath.Join(root, quarantine))
	entries, err := os.ReadDir(root)
	if err != nil {
		t.Fatal(err)
	}
	for _, entry := range entries {
		if !strings.HasPrefix(entry.Name(), "BRERA_RECOVERY_") || strings.HasSuffix(entry.Name(), ".meta") {
			continue
		}
		data, err := os.ReadFile(filepath.Join(root, entry.Name()))
		if err == nil && string(data) == want {
			_, err := os.ReadFile(filepath.Join(root, entry.Name()+".meta"))
			if err == nil {
				return
			}
		}
	}
	t.Fatalf("retained data %q not found", want)
}

func TestProjectMetadataIsNotHiddenAsDeleteQuarantine(t *testing.T) {
	root := t.TempDir()
	name := ".brera-project.json"
	if err := os.WriteFile(filepath.Join(root, name), []byte("{}"), 0o600); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	if got := status(t, do(t, s, http.MethodGet, name, nil, nil), http.StatusOK); got != "{}" {
		t.Fatalf("project metadata = %q", got)
	}
}

func TestRetainedDeleteIsRecoverableWithOriginalPath(t *testing.T) {
	root := t.TempDir()
	s := startTestServer(t, root, Config{})
	quarantine := ".brera-delete-00000000000000000000000000000009.tmp"
	var recovery string
	func() {
		s.mu.Lock()
		defer s.mu.Unlock()
		if err := os.WriteFile(filepath.Join(root, quarantine), []byte("recover"), 0o600); err != nil {
			t.Fatal(err)
		}
		if err := os.Mkdir(filepath.Join(root, "save"), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := s.createDeleteLease(quarantine, "save/original.sav"); err != nil {
			t.Fatal(err)
		}
		if err := s.retainDeleteQuarantine(quarantine); err != nil {
			t.Fatal(err)
		}
		entries, err := os.ReadDir(root)
		if err != nil {
			t.Fatal(err)
		}
		for _, entry := range entries {
			if strings.HasPrefix(entry.Name(), "BRERA_RECOVERY_") && !strings.HasSuffix(entry.Name(), ".meta") {
				recovery = entry.Name()
				break
			}
		}
		if recovery == "" {
			t.Fatal("recovery file not created")
		}
		metadata, err := os.ReadFile(filepath.Join(root, recovery+".meta"))
		if err != nil || strings.TrimSpace(string(metadata)) != "save/original.sav" {
			t.Fatalf("recovery metadata = %q, %v", metadata, err)
		}
	}()
	if got := status(t, do(t, s, http.MethodGet, recovery, nil, nil), http.StatusOK); got != "recover" {
		t.Fatalf("recovery GET = %q", got)
	}
	if got := status(t, do(t, s, http.MethodGet, recovery+".meta", nil, nil), http.StatusOK); got != "save/original.sav\n" {
		t.Fatalf("recovery metadata GET = %q", got)
	}
	status(t, do(t, s, methodPropfind, recovery+".meta", nil, map[string]string{"Depth": "0"}), http.StatusMultiStatus)
	status(t, do(t, s, http.MethodDelete, recovery+".meta", nil, nil), http.StatusMethodNotAllowed)
	base := s.URL()[:strings.LastIndex(s.URL(), "/")+1]
	status(t, do(t, s, methodMove, recovery, nil, map[string]string{"Destination": base + "save/original.sav", "Overwrite": "F"}), http.StatusCreated)
	if _, err := os.Lstat(filepath.Join(root, recovery+".meta")); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("recovery metadata remains after MOVE: %v", err)
	}
	orphanMetadata := "BRERA_RECOVERY_orphan.meta"
	if err := os.WriteFile(filepath.Join(root, orphanMetadata), []byte("save/orphan.sav\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	status(t, do(t, s, http.MethodDelete, orphanMetadata, nil, nil), http.StatusNoContent)
	if _, err := os.Lstat(filepath.Join(root, orphanMetadata)); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("orphan recovery metadata remains: %v", err)
	}
	if got := status(t, do(t, s, http.MethodGet, "save/original.sav", nil, nil), http.StatusOK); got != "recover" {
		t.Fatalf("recovered data = %q", got)
	}
	second := ".brera-delete-00000000000000000000000000000012.tmp"
	if err := os.WriteFile(filepath.Join(root, second), []byte("delete"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := s.createDeleteLease(second, "save/deleted.sav"); err != nil {
		t.Fatal(err)
	}
	if err := s.retainDeleteQuarantine(second); err != nil {
		t.Fatal(err)
	}
	entries, err := os.ReadDir(root)
	if err != nil {
		t.Fatal(err)
	}
	for _, entry := range entries {
		if strings.HasPrefix(entry.Name(), "BRERA_RECOVERY_") && !strings.HasSuffix(entry.Name(), ".meta") {
			recovery = entry.Name()
			break
		}
	}
	status(t, do(t, s, http.MethodDelete, recovery, nil, nil), http.StatusNoContent)
	if _, err := os.Lstat(filepath.Join(root, recovery+".meta")); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("recovery metadata remains after DELETE: %v", err)
	}
}

func TestRecoveryNamespaceRejectsNewPayloads(t *testing.T) {
	s := startTestServer(t, t.TempDir(), Config{})
	status(t, do(t, s, http.MethodPut, "BRERA_RECOVERY_new", strings.NewReader("x"), nil), http.StatusForbidden)
	status(t, do(t, s, methodMkcol, "BRERA_RECOVERY_new", nil, nil), http.StatusForbidden)
	status(t, do(t, s, http.MethodPut, "BRERA_RECOVERY_new.meta", strings.NewReader("x"), nil), http.StatusMethodNotAllowed)
}

func TestRecoveryMetadataCleanupIsBestEffort(t *testing.T) {
	cleanupErr := errors.New("metadata locked")
	called := ""
	cleanupRecoveryMetadata("BRERA_RECOVERY_payload", func(rel string) error {
		called = rel
		return cleanupErr
	})
	if called != "BRERA_RECOVERY_payload" {
		t.Fatalf("cleanup rel = %q", called)
	}
}

func TestDeleteQuarantineRecoveryIsParentBounded(t *testing.T) {
	root := t.TempDir()
	s := startTestServer(t, root, Config{})
	quarantine := "save/.brera-delete-00000000000000000000000000000010.tmp"
	func() {
		s.mu.Lock()
		defer s.mu.Unlock()
		if err := os.Mkdir(filepath.Join(root, "save"), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(quarantine)), []byte("lazy"), 0o600); err != nil {
			t.Fatal(err)
		}
		if err := s.createDeleteLease(quarantine, "save/original.sav"); err != nil {
			t.Fatal(err)
		}
		if err := s.activateDeleteLease(quarantine); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(root, deleteLeaseName(quarantine)), []byte("active 0 saveL29yaWdpbmFsLnNhdg"), 0o600); err != nil {
			t.Fatal(err)
		}
		if _, err := os.Lstat(filepath.Join(root, filepath.FromSlash(quarantine))); err != nil {
			t.Fatalf("quarantine disappeared before parent cleanup: %v", err)
		}
	}()
	status(t, do(t, s, http.MethodDelete, "save/missing", nil, nil), http.StatusNotFound)
	if _, err := os.Lstat(filepath.Join(root, filepath.FromSlash(quarantine))); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("parent cleanup did not recover quarantine: %v", err)
	}
}

func TestPartialDeleteRecoveryIsMarked(t *testing.T) {
	root := t.TempDir()
	s := startTestServer(t, root, Config{})
	s.mu.Lock()
	defer s.mu.Unlock()
	quarantine := ".brera-delete-00000000000000000000000000000011.tmp"
	if err := os.WriteFile(filepath.Join(root, quarantine), []byte("remaining"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := s.createDeleteLease(quarantine, "save/partial.sav"); err != nil {
		t.Fatal(err)
	}
	if err := s.markDeleteLeasePartial(quarantine); err != nil {
		t.Fatal(err)
	}
	if err := s.retainDeleteQuarantine(quarantine); err != nil {
		t.Fatal(err)
	}
	entries, err := os.ReadDir(root)
	if err != nil {
		t.Fatal(err)
	}
	for _, entry := range entries {
		if !strings.HasPrefix(entry.Name(), "BRERA_RECOVERY_") || strings.HasSuffix(entry.Name(), ".meta") {
			continue
		}
		metadata, err := os.ReadFile(filepath.Join(root, entry.Name()+".meta"))
		if err == nil && string(metadata) == "save/partial.sav\npartial-delete\n" {
			return
		}
	}
	t.Fatal("partial recovery metadata not found")
}

func TestCreateDeleteLeaseDoesNotReplaceExistingLease(t *testing.T) {
	root := t.TempDir()
	quarantine := ".brera-delete-00000000000000000000000000000013.tmp"
	lease := deleteLeaseName(quarantine)
	if err := os.WriteFile(filepath.Join(root, lease), []byte("existing provenance"), 0o600); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	err := s.createDeleteLease(quarantine, "save/new.sav")
	if !errors.Is(err, fs.ErrExist) {
		t.Fatalf("create error = %v, want exist", err)
	}
	data, err := os.ReadFile(filepath.Join(root, lease))
	if err != nil || string(data) != "existing provenance" {
		t.Fatalf("existing lease changed: %q, %v", data, err)
	}
}

func TestLeaseArtifactCleanupAndPendingBackup(t *testing.T) {
	root := t.TempDir()
	staleTemp := ".brera-lease-temp-00000000000000000000000000000001.tmp"
	if err := os.WriteFile(filepath.Join(root, staleTemp), []byte("stale"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Chtimes(filepath.Join(root, staleTemp), time.Now().Add(-standaloneLeaseGrace-time.Hour), time.Now().Add(-standaloneLeaseGrace-time.Hour)); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(filepath.Join(root, "save"), 0o755); err != nil {
		t.Fatal(err)
	}
	nestedTemp := filepath.Join(root, "save", staleTemp)
	if err := os.WriteFile(nestedTemp, []byte("nested stale"), 0o600); err != nil {
		t.Fatal(err)
	}
	old := time.Now().Add(-standaloneLeaseGrace - time.Hour)
	if err := os.Chtimes(nestedTemp, old, old); err != nil {
		t.Fatal(err)
	}
	opened, err := os.OpenRoot(root)
	if err != nil {
		t.Fatal(err)
	}
	defer opened.Close()
	s := &Server{root: opened, cleanupStop: make(chan struct{}), cleanupQueue: []string{"."}}
	if !s.runCleanupTraversal() {
		t.Fatal("cleanup traversal stopped early")
	}
	if _, err := os.Lstat(filepath.Join(root, staleTemp)); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("stale temp remains: %v", err)
	}
	if _, err := os.Lstat(nestedTemp); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("nested stale temp remains: %v", err)
	}
	lease := "save/.brera-delete-00000000000000000000000000000003.tmp.lease"
	backup := leaseBackupName(lease)
	if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(backup)), []byte("restore"), 0o600); err != nil {
		t.Fatal(err)
	}
	s.mu.Lock()
	err = s.recoverLeaseBackupLocked(lease)
	s.mu.Unlock()
	if err != nil {
		t.Fatal(err)
	}
	if got, err := os.ReadFile(filepath.Join(root, filepath.FromSlash(lease))); err != nil || string(got) != "restore" {
		t.Fatalf("backup was not restored: %q, %v", got, err)
	}
	if _, err := os.Lstat(filepath.Join(root, filepath.FromSlash(backup))); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("backup remains after restore: %v", err)
	}
	if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(backup)), []byte("stale"), 0o600); err != nil {
		t.Fatal(err)
	}
	s.mu.Lock()
	err = s.recoverLeaseBackupLocked(lease)
	s.mu.Unlock()
	if err != nil {
		t.Fatal(err)
	}
	if _, err := os.Lstat(filepath.Join(root, filepath.FromSlash(backup))); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("stale backup remains: %v", err)
	}
	ordinary := "save/notes.tmp.lease.backup"
	if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(ordinary)), []byte("keep"), 0o600); err != nil {
		t.Fatal(err)
	}
	if got, err := os.ReadFile(filepath.Join(root, filepath.FromSlash(ordinary))); err != nil || string(got) != "keep" {
		t.Fatalf("ordinary suffix file was changed: %q, %v", got, err)
	}
}

func TestNestedDeleteLeaseTemporarySharesParent(t *testing.T) {
	root := t.TempDir()
	if err := os.Mkdir(filepath.Join(root, "sav"), 0o755); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	rel := "sav/.brera-delete-00000000000000000000000000000003.tmp"
	temp, err := s.leaseTempName(rel)
	if err != nil {
		t.Fatal(err)
	}
	if path.Dir(temp) != path.Dir(deleteLeaseName(rel)) {
		t.Fatalf("lease temporary %q is not in lease directory %q", temp, rel)
	}
	if err := s.createDeleteLease(rel, "sav/save01.sav"); err != nil {
		t.Fatal(err)
	}
	if err := s.activateDeleteLease(rel); err != nil {
		t.Fatal(err)
	}
	if got, err := s.deleteLeaseOriginal(rel); err != nil || got != "sav/save01.sav" {
		t.Fatalf("lease original = %q, %v", got, err)
	}
}

func TestCleanupRestoresLeaseBackupBeforeQuarantineDecision(t *testing.T) {
	root := t.TempDir()
	s := startTestServer(t, root, Config{})
	quarantine := ".brera-delete-00000000000000000000000000000041.tmp"
	lease := deleteLeaseName(quarantine)
	backup := leaseBackupName(lease)
	original := base64.RawURLEncoding.EncodeToString([]byte("save/original.sav"))
	content := fmt.Sprintf("active %d %s", time.Now().Add(time.Hour).UnixNano(), original)
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := os.WriteFile(filepath.Join(root, quarantine), []byte("pending"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, backup), []byte(content), 0o600); err != nil {
		t.Fatal(err)
	}
	s.cleanupDeleteQuarantineEntryLocked(quarantine, quarantine)
	if got, err := os.ReadFile(filepath.Join(root, lease)); err != nil || string(got) != content {
		t.Fatalf("restored lease = %q, %v", got, err)
	}
	if got, err := os.ReadFile(filepath.Join(root, quarantine)); err != nil || string(got) != "pending" {
		t.Fatalf("active quarantine changed: %q, %v", got, err)
	}
	if _, err := os.Lstat(filepath.Join(root, backup)); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("lease backup remains: %v", err)
	}
}

func TestCleanupLeaseBackupsCoversDeepTailAndMixedCase(t *testing.T) {
	root := t.TempDir()
	for index := 0; index < 300; index++ {
		if err := os.Mkdir(filepath.Join(root, fmt.Sprintf("d%03d", index)), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	dir := "d299"
	leaseName := ".BRERA-DELETE-00000000000000000000000000000042.TMP.LEASE"
	backupName := leaseName + ".BACKUP"
	if err := os.WriteFile(filepath.Join(root, dir, backupName), []byte("restore"), 0o600); err != nil {
		t.Fatal(err)
	}
	opened, err := os.OpenRoot(root)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = opened.Close() })
	s := &Server{
		root:         opened,
		cleanupStop:  make(chan struct{}),
		cleanupQueue: []string{"."},
	}
	if !s.runCleanupTraversal() {
		t.Fatal("cleanup traversal stopped early")
	}
	if got, err := os.ReadFile(filepath.Join(root, dir, leaseName)); err != nil || string(got) != "restore" {
		t.Fatalf("tail mixed-case backup restore = %q, %v", got, err)
	}
	if _, err := os.Lstat(filepath.Join(root, dir, backupName)); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("tail mixed-case backup remains: %v", err)
	}
}

func TestDeleteLeaseReadsAreBounded(t *testing.T) {
	root := t.TempDir()
	s := startTestServer(t, root, Config{})
	quarantine := ".brera-delete-00000000000000000000000000000043.tmp"
	lease := filepath.Join(root, deleteLeaseName(quarantine))
	if err := os.WriteFile(lease, bytes.Repeat([]byte{'x'}, maxDeleteLeaseSize+1), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := s.readDeleteLease(quarantine); err == nil || !strings.Contains(err.Error(), "too large") {
		t.Fatalf("oversized lease error = %v", err)
	}
	if s.deleteLeaseActive(quarantine) {
		t.Fatal("oversized lease was active")
	}
	if _, err := s.deleteLeaseOriginal(quarantine); !errors.Is(err, errLeaseProvenance) {
		t.Fatalf("oversized lease provenance error = %v", err)
	}
}

func TestCleanupRunnerRepeatsAfterDelayedPass(t *testing.T) {
	root := t.TempDir()
	synctest.Test(t, func(t *testing.T) {
		opened, err := os.OpenRoot(root)
		if err != nil {
			t.Fatal(err)
		}
		s := &Server{
			root:         opened,
			cleanupTimer: time.NewTimer(standaloneLeaseGrace),
			cleanupStop:  make(chan struct{}),
			cleanupDone:  make(chan struct{}),
			cleanupQueue: []string{"."},
		}
		s.startCleanupRunner()
		defer func() {
			close(s.cleanupStop)
			<-s.cleanupDone
			s.cleanupTimer.Stop()
			_ = opened.Close()
		}()

		time.Sleep(cleanupStartupDelay)
		synctest.Wait()
		time.Sleep(standaloneLeaseGrace)
		synctest.Wait()

		artifact := filepath.Join(root, ".brera-lease-temp-00000000000000000000000000000044.tmp")
		if err := os.WriteFile(artifact, []byte("stale"), 0o600); err != nil {
			t.Fatal(err)
		}
		old := time.Now().Add(-standaloneLeaseGrace - time.Hour)
		if err := os.Chtimes(artifact, old, old); err != nil {
			t.Fatal(err)
		}
		time.Sleep(standaloneLeaseGrace)
		synctest.Wait()
		if _, err := os.Lstat(artifact); !errors.Is(err, fs.ErrNotExist) {
			t.Fatalf("repeated cleanup left stale artifact: %v", err)
		}
	})
}

func TestStartupRecoversTrackedOverwriteBackup(t *testing.T) {
	root := t.TempDir()
	if err := os.Mkdir(filepath.Join(root, "save"), 0o755); err != nil {
		t.Fatal(err)
	}
	destination := "save/data.sav"
	backup := "save/.brera-backup-00000000000000000000000000000021.tmp"
	marker := backupMarkerName(backup)
	if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(backup)), []byte("old"), 0o600); err != nil {
		t.Fatal(err)
	}
	metadata := base64.RawURLEncoding.EncodeToString([]byte(destination))
	if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(marker)), []byte(metadata), 0o600); err != nil {
		t.Fatal(err)
	}
	_ = startTestServer(t, root, Config{})

	deadline := time.Now().Add(startupRecoveryTimeout)
	for time.Now().Before(deadline) {
		data, err := os.ReadFile(filepath.Join(root, filepath.FromSlash(destination)))
		_, backupErr := os.Lstat(filepath.Join(root, filepath.FromSlash(backup)))
		_, markerErr := os.Lstat(filepath.Join(root, filepath.FromSlash(marker)))
		if err == nil && string(data) == "old" && errors.Is(backupErr, fs.ErrNotExist) && errors.Is(markerErr, fs.ErrNotExist) {
			return
		}
		time.Sleep(time.Millisecond)
	}
	t.Fatal("startup did not restore tracked overwrite backup")
}

func TestTrackedOverwriteRecoveryPreservesExistingDestination(t *testing.T) {
	root := t.TempDir()
	destination := "data.sav"
	backup := ".brera-backup-00000000000000000000000000000022.tmp"
	marker := backupMarkerName(backup)
	for name, content := range map[string]string{destination: "new", backup: "old"} {
		if err := os.WriteFile(filepath.Join(root, name), []byte(content), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	metadata := base64.RawURLEncoding.EncodeToString([]byte(destination))
	if err := os.WriteFile(filepath.Join(root, marker), []byte(metadata), 0o600); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	s.mu.Lock()
	s.recoverBackupMarkerLocked(context.Background(), marker)
	s.mu.Unlock()

	if got, err := os.ReadFile(filepath.Join(root, destination)); err != nil || string(got) != "new" {
		t.Fatalf("published destination = %q, %v", got, err)
	}
	for _, name := range []string{backup, marker} {
		if _, err := os.Lstat(filepath.Join(root, name)); err != nil {
			t.Fatalf("tracked artifact %s was removed: %v", name, err)
		}
	}
}

func TestTrackedOverwriteRecoveryPreservesNonEmptyDirectory(t *testing.T) {
	root := t.TempDir()
	destination := "published"
	backup := ".brera-backup-00000000000000000000000000000023.tmp"
	marker := backupMarkerName(backup)
	for _, name := range []string{destination, filepath.Join(backup, "nested")} {
		if err := os.MkdirAll(filepath.Join(root, name), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.WriteFile(filepath.Join(root, destination, "new.txt"), []byte("new"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, backup, "nested", "old.txt"), []byte("old"), 0o600); err != nil {
		t.Fatal(err)
	}
	metadata := base64.RawURLEncoding.EncodeToString([]byte(destination))
	if err := os.WriteFile(filepath.Join(root, marker), []byte(metadata), 0o600); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	s.mu.Lock()
	s.recoverBackupMarkerLocked(context.Background(), marker)
	s.mu.Unlock()

	if got, err := os.ReadFile(filepath.Join(root, destination, "new.txt")); err != nil || string(got) != "new" {
		t.Fatalf("published directory = %q, %v", got, err)
	}
	for _, name := range []string{backup, marker} {
		if _, err := os.Lstat(filepath.Join(root, name)); err != nil {
			t.Fatalf("tracked directory artifact %s was removed: %v", name, err)
		}
	}
}

func TestBackupMarkerSupportsCanonicalPathLimit(t *testing.T) {
	if _, err := requestPath(strings.Repeat("a", maxDAVPathSize+1)); err == nil {
		t.Fatal("oversized DAV path was accepted")
	}
	root := t.TempDir()
	parts := make([]string, 32)
	for index := range parts {
		parts[index] = strings.Repeat("d", 90) + fmt.Sprintf("%05d", index)
	}
	parent := path.Join(parts...)
	if err := os.MkdirAll(filepath.Join(root, filepath.FromSlash(parent)), 0o755); err != nil {
		t.Fatal(err)
	}
	destination := path.Join(parent, "data.sav")
	backup := path.Join(parent, ".brera-backup-00000000000000000000000000000024.tmp")
	marker := backupMarkerName(backup)
	metadata := base64.RawURLEncoding.EncodeToString([]byte(destination))
	if len(metadata) <= 4096 {
		t.Fatalf("marker fixture is too short: %d", len(metadata))
	}
	if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(marker)), []byte(metadata), 0o600); err != nil {
		t.Fatal(err)
	}
	opened, err := os.OpenRoot(root)
	if err != nil {
		t.Fatal(err)
	}
	defer opened.Close()
	s := &Server{root: opened, reserved: make(map[string]struct{})}
	gotBackup, gotDestination, relocated, err := s.backupMarkerDestination(marker)
	if err != nil {
		t.Fatal(err)
	}
	if gotBackup != backup || gotDestination != destination || relocated {
		t.Fatalf("marker = %q -> %q, want %q -> %q", gotBackup, gotDestination, backup, destination)
	}
}

func TestLeaseCleanupSerializesMutations(t *testing.T) {
	s := startTestServer(t, t.TempDir(), Config{})
	done := make(chan struct{})
	s.mu.Lock()
	go func() {
		s.cleanupLeaseBatch()
		close(done)
	}()
	select {
	case <-done:
		s.mu.Unlock()
		t.Fatal("lease cleanup bypassed mutation lock")
	case <-time.After(20 * time.Millisecond):
	}
	s.mu.Unlock()
	select {
	case <-done:
	case <-time.After(time.Second):
		t.Fatal("lease cleanup did not resume after mutation lock")
	}
}

func TestCreateLeaseRemovesNewLeaseAfterParentSyncFailure(t *testing.T) {
	syncErr := errors.New("parent sync failed")
	file := &recoveryTestFile{}
	var removed []string
	syncs := 0
	err := createLease("lease", "save/original.sav", leaseCreateOps{
		create: func(string) (recoveryFile, error) { return file, nil },
		remove: func(name string) error { removed = append(removed, name); return nil },
		syncParent: func(string) error {
			syncs++
			if syncs == 1 {
				return syncErr
			}
			return nil
		},
	})
	if !errors.Is(err, syncErr) {
		t.Fatalf("error = %v, want %v", err, syncErr)
	}
	if !reflect.DeepEqual(removed, []string{"lease"}) || syncs != 2 {
		t.Fatalf("cleanup = %#v, syncs = %d", removed, syncs)
	}
}

func TestUnknownLeaseProvenanceIsPreservedForRecovery(t *testing.T) {
	root := t.TempDir()
	s := startTestServer(t, root, Config{})
	s.mu.Lock()
	defer s.mu.Unlock()
	quarantine := ".brera-delete-00000000000000000000000000000014.tmp"
	if err := os.WriteFile(filepath.Join(root, quarantine), []byte("unknown"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, deleteLeaseName(quarantine)), []byte("active 0"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := s.activateDeleteLease(quarantine); !errors.Is(err, errLeaseProvenance) {
		t.Fatalf("activate error = %v", err)
	}
	if err := s.markDeleteLeasePartial(quarantine); !errors.Is(err, errLeaseProvenance) {
		t.Fatalf("partial error = %v", err)
	}
	if got, err := os.ReadFile(filepath.Join(root, deleteLeaseName(quarantine))); err != nil || string(got) != "active 0" {
		t.Fatalf("legacy lease changed: %q, %v", got, err)
	}
	if err := s.retainDeleteQuarantine(quarantine); err != nil {
		t.Fatal(err)
	}
	entries, err := os.ReadDir(root)
	if err != nil {
		t.Fatal(err)
	}
	for _, entry := range entries {
		if !strings.HasPrefix(entry.Name(), "BRERA_RECOVERY_") || strings.HasSuffix(entry.Name(), ".meta") {
			continue
		}
		metadata, err := os.ReadFile(filepath.Join(root, entry.Name()+".meta"))
		if err == nil && string(metadata) == "\npartial-delete\nprovenance-unavailable\n" {
			return
		}
	}
	t.Fatal("unknown provenance recovery metadata not found")
}

func TestRetainRecoveryWritesMetadataBeforeRenameAndCleansFailure(t *testing.T) {
	recovery := "BRERA_RECOVERY_test"
	metadata := recovery + ".meta"
	createErr := errors.New("sync failed")
	var removed []string
	err := retainRecovery("quarantine", recovery, "save/original.sav", false, false, recoveryOps{
		create: func(string) (recoveryFile, error) { return &recoveryTestFile{syncErr: createErr}, nil },
		rename: func(string, string) error {
			t.Fatal("rename ran after metadata failure")
			return nil
		},
		remove:      func(name string) error { removed = append(removed, name); return nil },
		removeLease: func(string) error { t.Fatal("lease removed after metadata failure"); return nil },
		syncParent:  func(string) error { return nil },
	})
	if !errors.Is(err, createErr) {
		t.Fatalf("error = %v, want %v", err, createErr)
	}
	if !reflect.DeepEqual(removed, []string{metadata}) {
		t.Fatalf("removed = %#v", removed)
	}

	removed = nil
	createFailure := errors.New("metadata already exists")
	err = retainRecovery("quarantine", recovery, "save/original.sav", false, false, recoveryOps{
		create: func(string) (recoveryFile, error) { return nil, createFailure },
		rename: func(string, string) error {
			t.Fatal("rename ran after create failure")
			return nil
		},
		remove:      func(name string) error { removed = append(removed, name); return nil },
		removeLease: func(string) error { t.Fatal("lease removed after create failure"); return nil },
		syncParent:  func(string) error { t.Fatal("sync ran after create failure"); return nil },
	})
	if !errors.Is(err, createFailure) {
		t.Fatalf("error = %v, want %v", err, createFailure)
	}
	if len(removed) != 0 {
		t.Fatalf("create failure removed existing metadata: %#v", removed)
	}

	removed = nil
	renameErr := errors.New("rename failed")
	err = retainRecovery("quarantine", recovery, "save/original.sav", false, false, recoveryOps{
		create:      func(string) (recoveryFile, error) { return &recoveryTestFile{}, nil },
		rename:      func(string, string) error { return renameErr },
		remove:      func(name string) error { removed = append(removed, name); return nil },
		removeLease: func(string) error { t.Fatal("lease removed after rename failure"); return nil },
		syncParent:  func(string) error { return nil },
	})
	if !errors.Is(err, renameErr) {
		t.Fatalf("error = %v, want %v", err, renameErr)
	}
	if !reflect.DeepEqual(removed, []string{metadata}) {
		t.Fatalf("removed = %#v", removed)
	}
}

func TestRetainRecoveryKeepsDurableMetadataAfterRename(t *testing.T) {
	file := &recoveryTestFile{}
	var calls []string
	err := retainRecovery("quarantine", "BRERA_RECOVERY_test", "save/original.sav", true, false, recoveryOps{
		create: func(name string) (recoveryFile, error) {
			calls = append(calls, "create:"+name)
			return file, nil
		},
		rename: func(old, new string) error {
			calls = append(calls, "rename:"+old+":"+new)
			return nil
		},
		remove: func(string) error { t.Fatal("successful recovery removed metadata"); return nil },
		removeLease: func(name string) error {
			calls = append(calls, "lease:"+name)
			return nil
		},
		syncParent: func(name string) error {
			calls = append(calls, "sync:"+name)
			return nil
		},
	})
	if err != nil {
		t.Fatal(err)
	}
	if got := file.String(); got != "save/original.sav\npartial-delete\n" {
		t.Fatalf("metadata = %q", got)
	}
	want := []string{"create:BRERA_RECOVERY_test.meta", "sync:BRERA_RECOVERY_test.meta", "rename:quarantine:BRERA_RECOVERY_test", "sync:BRERA_RECOVERY_test", "lease:quarantine", "sync:quarantine"}
	if !reflect.DeepEqual(calls, want) {
		t.Fatalf("calls = %#v, want %#v", calls, want)
	}
}

type recoveryTestFile struct {
	bytes.Buffer
	syncErr  error
	closeErr error
}

func (f *recoveryTestFile) Sync() error  { return f.syncErr }
func (f *recoveryTestFile) Close() error { return f.closeErr }

func TestQuarantineDeleteLeavesConcurrentReplacementUntouched(t *testing.T) {
	old := deleteTestInfo{id: "old", mode: fs.ModeDir}
	new := deleteTestInfo{id: "new", mode: fs.ModeDir}
	entries := map[string]deleteTestInfo{"save": old}
	const quarantine = ".brera-delete-test.tmp"
	removed := ""
	err := quarantineDeleteTree("save", deleteTreeOps{
		validate: func(name string) (fs.FileInfo, error) {
			info, ok := entries[name]
			if !ok {
				return nil, fs.ErrNotExist
			}
			return info, nil
		},
		precondition: func(string) (bool, error) { return true, nil },
		tempName:     func(string) (string, error) { return quarantine, nil },
		retain:       func(string) error { return nil },
		activate:     func(string) error { return nil },
		rename: func(old, newName string) error {
			entries[newName] = entries[old]
			delete(entries, old)
			entries[old] = new
			return nil
		},
		lstat:    func(name string) (fs.FileInfo, error) { return entries[name], nil },
		sameFile: func(a, b fs.FileInfo) bool { return a.(deleteTestInfo).id == b.(deleteTestInfo).id },
		removeAll: func(name string) error {
			removed = name
			delete(entries, name)
			return nil
		},
	})
	if err != nil {
		t.Fatal(err)
	}
	if removed != quarantine {
		t.Fatalf("removed = %q, want quarantine %q", removed, quarantine)
	}
	if got, ok := entries["save"]; !ok || got.id != new.id {
		t.Fatalf("concurrent replacement was changed: %#v", entries)
	}
	if _, ok := entries[quarantine]; ok {
		t.Fatalf("quarantine remains after success: %#v", entries)
	}
}

func TestQuarantineDeleteRetainsTreeOnFailure(t *testing.T) {
	info := deleteTestInfo{id: "save", mode: fs.ModeDir}
	entries := map[string]deleteTestInfo{"save": info}
	const quarantine = ".brera-delete-test.tmp"
	failure := errors.New("remove failed")
	err := quarantineDeleteTree("save", deleteTreeOps{
		validate:     func(name string) (fs.FileInfo, error) { return entries[name], nil },
		precondition: func(string) (bool, error) { return true, nil },
		tempName:     func(string) (string, error) { return quarantine, nil },
		retain:       func(string) error { return nil },
		activate:     func(string) error { return nil },
		rename: func(old, newName string) error {
			entries[newName] = entries[old]
			delete(entries, old)
			return nil
		},
		lstat:     func(name string) (fs.FileInfo, error) { return entries[name], nil },
		sameFile:  func(a, b fs.FileInfo) bool { return a.(deleteTestInfo).id == b.(deleteTestInfo).id },
		removeAll: func(string) error { return failure },
	})
	if !errors.Is(err, failure) {
		t.Fatalf("error = %v, want %v", err, failure)
	}
	if _, ok := entries["save"]; ok {
		t.Fatalf("failed delete restored an unsafe public path: %#v", entries)
	}
	if got, ok := entries[quarantine]; !ok || got.id != info.id {
		t.Fatalf("failed delete lost quarantine: %#v", entries)
	}
}

func TestQuarantineDeleteRetainsChangedTarget(t *testing.T) {
	info := deleteTestInfo{id: "old", mode: fs.ModeDir}
	entries := map[string]deleteTestInfo{"save": info}
	const quarantine = ".brera-delete-test.tmp"
	removed := false
	err := quarantineDeleteTree("save", deleteTreeOps{
		validate:     func(name string) (fs.FileInfo, error) { return entries[name], nil },
		precondition: func(string) (bool, error) { return true, nil },
		tempName:     func(string) (string, error) { return quarantine, nil },
		retain:       func(string) error { return nil },
		activate:     func(string) error { return nil },
		rename: func(old, newName string) error {
			delete(entries, old)
			entries[newName] = deleteTestInfo{id: "changed", mode: fs.ModeDir}
			return nil
		},
		lstat:     func(name string) (fs.FileInfo, error) { return entries[name], nil },
		sameFile:  func(a, b fs.FileInfo) bool { return a.(deleteTestInfo).id == b.(deleteTestInfo).id },
		removeAll: func(string) error { removed = true; return nil },
	})
	if !errors.Is(err, errDeleteChanged) {
		t.Fatalf("error = %v, want %v", err, errDeleteChanged)
	}
	if removed {
		t.Fatal("changed quarantine was removed")
	}
	if _, ok := entries[quarantine]; !ok {
		t.Fatalf("changed quarantine was not retained: %#v", entries)
	}
}

func TestQuarantineDeleteRechecksPreconditionBeforeRename(t *testing.T) {
	info := deleteTestInfo{id: "save", mode: fs.ModeDir}
	entries := map[string]deleteTestInfo{"save": info}
	renamed := false
	checks := 0
	err := quarantineDeleteTree("save", deleteTreeOps{
		validate: func(name string) (fs.FileInfo, error) { return entries[name], nil },
		precondition: func(name string) (bool, error) {
			checks++
			return checks == 1 && name == "save", nil
		},
		tempName: func(string) (string, error) { return ".brera-delete-test.tmp", nil },
		retain:   func(string) error { return nil },
		activate: func(string) error { return nil },
		rename: func(string, string) error {
			renamed = true
			return nil
		},
		lstat:     func(name string) (fs.FileInfo, error) { return entries[name], nil },
		sameFile:  func(fs.FileInfo, fs.FileInfo) bool { return true },
		removeAll: func(string) error { return nil },
	})
	if !errors.Is(err, errDeletePrecondition) {
		t.Fatalf("error = %v, want %v", err, errDeletePrecondition)
	}
	if renamed {
		t.Fatal("stale precondition renamed the target")
	}
}

func TestQuarantineDeleteRechecksPreconditionAfterRename(t *testing.T) {
	info := deleteTestInfo{id: "save", mode: fs.ModeDir}
	entries := map[string]deleteTestInfo{"save": info}
	const quarantine = ".brera-delete-test.tmp"
	const retained = ".brera-retained-test.tmp"
	removed := false
	var checked []string
	err := quarantineDeleteTree("save", deleteTreeOps{
		validate: func(name string) (fs.FileInfo, error) { return entries[name], nil },
		precondition: func(name string) (bool, error) {
			checked = append(checked, name)
			return name != quarantine, nil
		},
		tempName: func(string) (string, error) { return quarantine, nil },
		retain: func(name string) error {
			entries[retained] = entries[name]
			delete(entries, name)
			return nil
		},
		activate: func(string) error { return nil },
		rename: func(old, newName string) error {
			entries[newName] = entries[old]
			delete(entries, old)
			return nil
		},
		lstat:    func(name string) (fs.FileInfo, error) { return entries[name], nil },
		sameFile: func(a, b fs.FileInfo) bool { return a.(deleteTestInfo).id == b.(deleteTestInfo).id },
		removeAll: func(string) error {
			removed = true
			return nil
		},
	})
	if !errors.Is(err, errDeletePrecondition) {
		t.Fatalf("error = %v, want %v", err, errDeletePrecondition)
	}
	if !reflect.DeepEqual(checked, []string{"save", "save", quarantine}) {
		t.Fatalf("precondition paths = %#v", checked)
	}
	if removed {
		t.Fatal("changed quarantine was removed")
	}
	if _, ok := entries[retained]; !ok {
		t.Fatalf("changed quarantine was not retained: %#v", entries)
	}
}

func TestQuarantineDeleteRetainFailureIsMarked(t *testing.T) {
	info := deleteTestInfo{id: "save", mode: fs.ModeDir}
	entries := map[string]deleteTestInfo{"save": info}
	const quarantine = ".brera-delete-test.tmp"
	retainErr := errors.New("retain failed")
	err := quarantineDeleteTree("save", deleteTreeOps{
		validate: func(name string) (fs.FileInfo, error) { return entries[name], nil },
		precondition: func(name string) (bool, error) {
			return name != quarantine, nil
		},
		tempName: func(string) (string, error) { return quarantine, nil },
		retain:   func(string) error { return retainErr },
		activate: func(string) error { return nil },
		rename: func(old, newName string) error {
			entries[newName] = entries[old]
			delete(entries, old)
			return nil
		},
		lstat:     func(name string) (fs.FileInfo, error) { return entries[name], nil },
		sameFile:  func(a, b fs.FileInfo) bool { return a.(deleteTestInfo).id == b.(deleteTestInfo).id },
		removeAll: func(string) error { t.Fatal("removed retained data"); return nil },
	})
	if !errors.Is(err, errRetainFailed) || !errors.Is(err, errDeletePrecondition) {
		t.Fatalf("error = %v, want retain and precondition failures", err)
	}
	if _, ok := entries[quarantine]; !ok {
		t.Fatalf("retain failure lost quarantine: %#v", entries)
	}
}

type deleteTestInfo struct {
	id   string
	mode fs.FileMode
}

func (i deleteTestInfo) Name() string       { return i.id }
func (i deleteTestInfo) Size() int64        { return 0 }
func (i deleteTestInfo) Mode() fs.FileMode  { return i.mode }
func (i deleteTestInfo) ModTime() time.Time { return time.Time{} }
func (i deleteTestInfo) IsDir() bool        { return i.mode.IsDir() }
func (i deleteTestInfo) Sys() any           { return nil }

func TestCloseWaitsForPutCleanup(t *testing.T) {
	root := t.TempDir()
	s := startTestServer(t, root, Config{})
	reader, writer := io.Pipe()
	req, err := http.NewRequest(http.MethodPut, s.URL()[:strings.LastIndex(s.URL(), "/")+1]+testSaveFile, reader)
	if err != nil {
		t.Fatal(err)
	}
	result := make(chan error, 1)
	go func() {
		resp, err := http.DefaultClient.Do(req)
		if resp != nil {
			resp.Body.Close()
		}
		result <- err
	}()
	if _, err := writer.Write([]byte("partial")); err != nil {
		t.Fatal(err)
	}
	closed := make(chan error, 1)
	go func() { closed <- s.Close() }()
	select {
	case <-closed:
	case <-time.After(time.Second):
		t.Fatal("Close did not wait for in-flight PUT")
	}
	_ = writer.Close()
	select {
	case <-result:
	case <-time.After(time.Second):
		t.Fatal("PUT client did not return")
	}
	entries, err := os.ReadDir(root)
	if err != nil {
		t.Fatal(err)
	}
	for _, entry := range entries {
		if strings.HasPrefix(entry.Name(), ".brera-") {
			t.Fatalf("temporary PUT file remains: %s", entry.Name())
		}
	}
}

func TestCloseStopsLeaseCleanupRunner(t *testing.T) {
	s := startTestServer(t, t.TempDir(), Config{})
	done := s.cleanupDone
	if done == nil || s.cleanupTimer == nil {
		t.Fatal("lease cleanup runner was not started")
	}
	if err := s.Close(); err != nil {
		t.Fatal(err)
	}
	select {
	case <-done:
	case <-time.After(time.Second):
		t.Fatal("lease cleanup runner outlived Close")
	}
	if dir, err := s.root.Open("."); err == nil {
		_ = dir.Close()
		t.Fatal("root remains open after Close")
	}
}

func TestPropfindDepthAndUnsafePaths(t *testing.T) {
	root := t.TempDir()
	if err := os.Mkdir(filepath.Join(root, "dir"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, "dir", "one.txt"), []byte("1"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, testHiddenLog), []byte("x"), 0o644); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{Reserved: []string{testHiddenLog}})

	body := status(t, do(t, s, "PROPFIND", "", nil, map[string]string{"Depth": "1"}), http.StatusMultiStatus)
	if !strings.Contains(body, "/dir/") || strings.Contains(body, testHiddenLog) {
		t.Fatalf("unexpected PROPFIND body: %s", body)
	}
	status(t, do(t, s, "PROPFIND", "dir", nil, map[string]string{"Depth": "infinity"}), http.StatusBadRequest)

	req := httptest.NewRequest(http.MethodGet, s.base+"../outside", nil)
	req.Host = s.host
	result := httptest.NewRecorder()
	s.serveHTTP(result, req)
	if result.Code != http.StatusBadRequest {
		t.Fatalf("traversal status = %d", result.Code)
	}
	for _, rawPath := range []string{s.base + "%2e%2e/outside", s.base + "dir%5cone.txt"} {
		req := httptest.NewRequest(http.MethodGet, rawPath, nil)
		req.Host = s.host
		result := httptest.NewRecorder()
		s.serveHTTP(result, req)
		if result.Code != http.StatusBadRequest {
			t.Fatalf("encoded unsafe path %q status = %d", rawPath, result.Code)
		}
	}
	status(t, do(t, s, http.MethodGet, "dir", nil, nil), http.StatusForbidden)

	large := httptest.NewRequest(http.MethodPut, s.base+"large", bytes.NewReader(nil))
	large.Host = s.host
	large.ContentLength = maxPutSize + 1
	largeResult := httptest.NewRecorder()
	s.serveHTTP(largeResult, large)
	if largeResult.Code != http.StatusRequestEntityTooLarge {
		t.Fatalf("large PUT status = %d", largeResult.Code)
	}
}

func TestPropfindRejectsBoundedEntryAndResponseLimits(t *testing.T) {
	root := t.TempDir()
	for _, name := range []string{"one", "two", "three"} {
		if err := os.WriteFile(filepath.Join(root, name), []byte(name), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	s := startTestServer(t, root, Config{})
	s.davEntryLimit = 2
	entries := do(t, s, methodPropfind, "", nil, map[string]string{"Depth": "1"})
	if got := entries.Header.Get("X-Brera-Error"); got != "directory-listing-too-large" {
		t.Fatalf("entry limit error = %q", got)
	}
	status(t, entries, http.StatusInsufficientStorage)
	s.davEntryLimit = 10
	s.davResponseLimit = 100
	response := do(t, s, methodPropfind, "", nil, map[string]string{"Depth": "1"})
	if got := response.Header.Get("X-Brera-Error"); got != "directory-listing-too-large" {
		t.Fatalf("response limit error = %q", got)
	}
	status(t, response, http.StatusInsufficientStorage)
}

func TestRootEscapingSymlinkIsRejected(t *testing.T) {
	root := t.TempDir()
	outside := filepath.Join(t.TempDir(), "outside.txt")
	if err := os.WriteFile(outside, []byte("outside"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, filepath.Join(root, "escape")); err != nil {
		t.Skipf(symlinkUnavailableFmt, err)
	}
	s := startTestServer(t, root, Config{})
	resp := do(t, s, http.MethodGet, "escape", nil, nil)
	defer resp.Body.Close()
	if resp.StatusCode < 400 || resp.StatusCode >= 500 {
		t.Fatalf("outside symlink status = %d", resp.StatusCode)
	}
}

func TestInRootSymlinkCannotExposeUnavailableTarget(t *testing.T) {
	root := t.TempDir()
	private := ".brera-delete-00000000000000000000000000000001.tmp"
	reserved := testHiddenLog
	if err := os.WriteFile(filepath.Join(root, private), []byte("private"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, reserved), []byte("reserved"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, "public.txt"), []byte("public"), 0o600); err != nil {
		t.Fatal(err)
	}
	for alias, target := range map[string]string{
		"private-alias":  private,
		"reserved-alias": reserved,
		"public-alias":   "public.txt",
	} {
		if err := os.Symlink(target, filepath.Join(root, alias)); err != nil {
			t.Skipf(symlinkUnavailableFmt, err)
		}
	}
	s := startTestServer(t, root, Config{Reserved: []string{reserved}})
	for _, alias := range []string{"private-alias", "reserved-alias"} {
		status(t, do(t, s, http.MethodGet, alias, nil, nil), http.StatusNotFound)
		status(t, do(t, s, methodPropfind, alias, nil, map[string]string{"Depth": "0"}), http.StatusNotFound)
	}
	body := status(t, do(t, s, methodPropfind, "", nil, map[string]string{"Depth": "1"}), http.StatusMultiStatus)
	if strings.Contains(body, "private-alias") || strings.Contains(body, "reserved-alias") {
		t.Fatalf("unavailable symlink leaked into PROPFIND: %s", body)
	}
	if got := status(t, do(t, s, http.MethodGet, "public-alias", nil, nil), http.StatusOK); got != "public" {
		t.Fatalf("public symlink GET = %q", got)
	}
}

func TestStartupRecoversStaleAndPartialDeleteQuarantines(t *testing.T) {
	root := t.TempDir()
	if err := os.Mkdir(filepath.Join(root, "save"), 0o755); err != nil {
		t.Fatal(err)
	}
	quarantines := []struct {
		name    string
		content string
		state   string
	}{
		{".brera-delete-00000000000000000000000000000001.tmp", "partial", "partial"},
		{".brera-delete-00000000000000000000000000000002.tmp", "stale", "active 0"},
	}
	for _, quarantine := range quarantines {
		rel := path.Join("save", quarantine.name)
		if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(rel)), []byte(quarantine.content), 0o600); err != nil {
			t.Fatal(err)
		}
		original := base64.RawURLEncoding.EncodeToString([]byte(path.Join("save", quarantine.content+".sav")))
		if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(deleteLeaseName(rel))), []byte(quarantine.state+" "+original), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	_ = startTestServer(t, root, Config{})
	want := map[string]bool{"partial": false, "stale": false}
	deadline := time.Now().Add(startupRecoveryTimeout)
	for time.Now().Before(deadline) {
		entries, err := os.ReadDir(filepath.Join(root, "save"))
		if err != nil {
			t.Fatal(err)
		}
		for _, entry := range entries {
			if !strings.HasPrefix(entry.Name(), "BRERA_RECOVERY_") || strings.HasSuffix(entry.Name(), ".meta") {
				continue
			}
			content, err := os.ReadFile(filepath.Join(root, "save", entry.Name()))
			if err != nil {
				t.Fatal(err)
			}
			if _, ok := want[string(content)]; ok {
				want[string(content)] = true
			}
		}
		if want["partial"] && want["stale"] {
			return
		}
		time.Sleep(10 * time.Millisecond)
	}
	t.Fatalf("startup did not recover quarantines: %#v", want)
}

func TestStartupRecoversLateDeleteQuarantine(t *testing.T) {
	root := t.TempDir()
	const directories = 300
	for index := 0; index < directories; index++ {
		if err := os.Mkdir(filepath.Join(root, fmt.Sprintf("d%03d", index)), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	dir := fmt.Sprintf("d%03d", directories-1)
	quarantine := ".brera-delete-00000000000000000000000000000003.tmp"
	rel := path.Join(dir, quarantine)
	if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(rel)), []byte("late"), 0o600); err != nil {
		t.Fatal(err)
	}
	original := base64.RawURLEncoding.EncodeToString([]byte(path.Join(dir, "late.sav")))
	if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(deleteLeaseName(rel))), []byte("partial "+original), 0o600); err != nil {
		t.Fatal(err)
	}
	_ = startTestServer(t, root, Config{})
	deadline := time.Now().Add(startupRecoveryTimeout)
	for time.Now().Before(deadline) {
		entries, err := os.ReadDir(filepath.Join(root, dir))
		if err != nil {
			t.Fatal(err)
		}
		for _, entry := range entries {
			if !strings.HasPrefix(entry.Name(), "BRERA_RECOVERY_") || strings.HasSuffix(entry.Name(), ".meta") {
				continue
			}
			content, err := os.ReadFile(filepath.Join(root, dir, entry.Name()))
			if err != nil {
				t.Fatal(err)
			}
			if string(content) == "late" {
				return
			}
		}
		time.Sleep(10 * time.Millisecond)
	}
	t.Fatal("startup did not recover late quarantine")
}

func TestPropfindSkipsDirectorySymlinkCycle(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "target.txt"), []byte("target"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(".", filepath.Join(root, "loop")); err != nil {
		t.Skipf(symlinkUnavailableFmt, err)
	}
	if err := os.Symlink("target.txt", filepath.Join(root, testFileLink)); err != nil {
		t.Skipf(symlinkUnavailableFmt, err)
	}
	s := startTestServer(t, root, Config{})
	status(t, do(t, s, "PROPFIND", "loop", nil, map[string]string{"Depth": "1"}), http.StatusForbidden)
	body := status(t, do(t, s, "PROPFIND", "", nil, map[string]string{"Depth": "1"}), http.StatusMultiStatus)
	if strings.Contains(body, "loop") {
		t.Fatalf("directory symlink leaked into root listing: %s", body)
	}
	if !strings.Contains(body, testFileLink) {
		t.Fatalf("regular-file symlink missing from root listing: %s", body)
	}
	if got := status(t, do(t, s, http.MethodGet, testFileLink, nil, nil), http.StatusOK); got != "target" {
		t.Fatalf("regular-file symlink GET = %q", got)
	}
}

func TestSessionsWaitForEveryTabAndGrace(t *testing.T) {
	s := startTestServer(t, t.TempDir(), Config{Grace: 40 * time.Millisecond})
	first := do(t, s, http.MethodGet, "_session", nil, nil)
	second := do(t, s, http.MethodGet, "_session", nil, nil)
	if first.StatusCode != http.StatusOK || second.StatusCode != http.StatusOK {
		t.Fatalf("stream status: %s / %s", first.Status, second.Status)
	}
	first.Body.Close()
	select {
	case <-s.Done():
		t.Fatal("server exited while a session remains")
	case <-time.After(70 * time.Millisecond):
	}
	second.Body.Close()
	select {
	case <-s.Done():
	case <-time.After(time.Second):
		t.Fatal("server did not exit after last session")
	}
}

func TestGraceCallbackRechecksReconnect(t *testing.T) {
	s := startTestServer(t, t.TempDir(), Config{Grace: 100 * time.Millisecond})
	s.connect()
	s.disconnect()
	s.session.Lock()
	generation := s.generation
	s.session.Unlock()
	s.connect()
	s.finishAfterGrace(generation)
	select {
	case <-s.Done():
		t.Fatal("grace callback finished after reconnect")
	case <-time.After(20 * time.Millisecond):
	}
}

func TestStartupTimeoutFinishesWithoutSession(t *testing.T) {
	s := startTestServer(t, t.TempDir(), Config{StartupTimeout: 25 * time.Millisecond})
	select {
	case <-s.Done():
	case <-time.After(time.Second):
		t.Fatal("startup timeout did not finish server")
	}
}

func TestStartupExpirationAndConnectAreLinearized(t *testing.T) {
	connected := &Server{}
	if !connected.connect() {
		t.Fatal("first session was rejected")
	}
	if connected.expireStartup() {
		t.Fatal("startup expired after a session connected")
	}
	if connected.sessionClosed {
		t.Fatal("connected session was marked closed")
	}

	expired := &Server{}
	if !expired.expireStartup() {
		t.Fatal("unused startup did not expire")
	}
	if expired.connect() {
		t.Fatal("session connected after startup expiration")
	}

	grace := &Server{done: make(chan struct{}), generation: 1}
	grace.finishAfterGrace(1)
	if grace.connect() {
		t.Fatal("session connected after grace expiration")
	}
}

func TestCloseDoesNotScheduleGraceAfterSessionDisconnect(t *testing.T) {
	s := startTestServer(t, t.TempDir(), Config{Grace: time.Hour})
	response := do(t, s, http.MethodGet, "_session", nil, nil)
	if response.StatusCode != http.StatusOK {
		response.Body.Close()
		t.Fatalf("session status = %s", response.Status)
	}
	if err := s.Close(); err != nil {
		response.Body.Close()
		t.Fatal(err)
	}
	response.Body.Close()
	s.session.Lock()
	defer s.session.Unlock()
	if !s.sessionClosed || s.active != 0 || s.timer != nil {
		t.Fatalf("closed session state = closed %t, active %d, timer %v", s.sessionClosed, s.active, s.timer)
	}
}

func TestWindowOwnedServerRequiresExplicitClose(t *testing.T) {
	s := startTestServer(t, t.TempDir(), Config{WindowOwned: true, Grace: 10 * time.Millisecond, StartupTimeout: 10 * time.Millisecond})
	s.connect()
	s.disconnect()
	select {
	case <-s.Done():
		t.Fatal("window-owned server finished automatically")
	case <-time.After(50 * time.Millisecond):
	}
	if err := s.Close(); err != nil {
		t.Fatal(err)
	}
	select {
	case <-s.Done():
	case <-time.After(time.Second):
		t.Fatal("Close did not finish window-owned server")
	}
}

func TestRunUsesInjectedBrowserOpener(t *testing.T) {
	root := t.TempDir()
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	opened := make(chan string, 1)
	errCh := make(chan error, 1)
	go func() {
		errCh <- Run(ctx, Config{
			Root: root,
			HTML: []byte("<body></body>"),
			OpenBrowser: func(rawURL string) error {
				opened <- rawURL
				return nil
			},
		})
	}()
	select {
	case rawURL := <-opened:
		if !strings.Contains(rawURL, "/player.html") {
			t.Fatalf("opener URL = %q", rawURL)
		}
		cancel()
	case <-time.After(time.Second):
		t.Fatal("opener was not called")
	}
	if err := <-errCh; !errorsIsContextCanceled(err) {
		t.Fatalf("Run error = %v", err)
	}
}

func TestRunRejectsWindowOwnedServer(t *testing.T) {
	err := Run(context.Background(), Config{
		Root:        t.TempDir(),
		HTML:        []byte("<body></body>"),
		WindowOwned: true,
	})
	if err == nil || !strings.Contains(err.Error(), "WindowOwned") {
		t.Fatalf("Run error = %v, want WindowOwned configuration error", err)
	}
}

func errorsIsContextCanceled(err error) bool { return err == context.Canceled }
