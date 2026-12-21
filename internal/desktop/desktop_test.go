package desktop

import (
	"context"
	"errors"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/crgimenes/glaze"
)

type testWebView struct {
	run            chan struct{}
	terminated     chan struct{}
	dispatched     chan struct{}
	destroyed      chan struct{}
	allowDispatch  chan struct{}
	dispatch       func()
	bindings       map[string]any
	init           string
	pickPath       string
	openDirectory  func(glaze.FileDialogOptions) (string, error)
	dispatchedOnce sync.Once
	destroyedOnce  sync.Once
	terminatedOnce sync.Once
}

type teardownRaceWebView struct {
	terminateEntered chan struct{}
	allowTerminate   chan struct{}
}

func (w *teardownRaceWebView) Run()                         { <-w.terminateEntered }
func (w *teardownRaceWebView) Terminate()                   { close(w.terminateEntered); <-w.allowTerminate }
func (w *teardownRaceWebView) Dispatch(f func())            { f() }
func (w *teardownRaceWebView) Destroy()                     {}
func (w *teardownRaceWebView) SetTitle(string)              {}
func (w *teardownRaceWebView) SetSize(int, int, glaze.Hint) {}
func (w *teardownRaceWebView) Navigate(string)              {}
func (w *teardownRaceWebView) Init(string)                  {}
func (w *teardownRaceWebView) Bind(string, any) error       { return nil }
func (w *teardownRaceWebView) OpenDirectory(glaze.FileDialogOptions) (string, error) {
	return "", nil
}

func newTestWebView() *testWebView {
	return &testWebView{
		run:           make(chan struct{}),
		terminated:    make(chan struct{}),
		dispatched:    make(chan struct{}),
		destroyed:     make(chan struct{}),
		allowDispatch: make(chan struct{}),
		bindings:      make(map[string]any),
	}
}

func (w *testWebView) Run() {
	close(w.run)
	w.dispatch()
	<-w.terminated
}
func (w *testWebView) Terminate() { w.terminatedOnce.Do(func() { close(w.terminated) }) }
func (w *testWebView) Dispatch(f func()) {
	w.dispatchedOnce.Do(func() { close(w.dispatched) })
	<-w.allowDispatch
	w.dispatch = f
}
func (w *testWebView) Destroy()                     { w.destroyedOnce.Do(func() { close(w.destroyed) }) }
func (w *testWebView) SetTitle(string)              {}
func (w *testWebView) SetSize(int, int, glaze.Hint) {}
func (w *testWebView) Navigate(string)              {}
func (w *testWebView) Init(value string)            { w.init = value }
func (w *testWebView) Bind(name string, value any) error {
	w.bindings[name] = value
	return nil
}
func (w *testWebView) OpenDirectory(options glaze.FileDialogOptions) (string, error) {
	if w.openDirectory != nil {
		return w.openDirectory(options)
	}
	return w.pickPath, nil
}

func TestRunDoesNotCreateWebViewForCanceledContext(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	called := false
	err := run(ctx, Config{HTML: []byte("<body></body>")}, func(bool) (webView, error) {
		called = true
		return newTestWebView(), nil
	})
	if !errors.Is(err, context.Canceled) {
		t.Fatalf("run error = %v, want context canceled", err)
	}
	if called {
		t.Fatal("created a webview for a canceled context")
	}
}

func TestRunTerminatesWebViewWhenContextIsCanceled(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	w := newTestWebView()
	close(w.allowDispatch)
	errCh := make(chan error, 1)
	go func() {
		errCh <- run(ctx, Config{Root: t.TempDir(), HTML: []byte("<body></body>")}, func(bool) (webView, error) {
			return w, nil
		})
	}()
	select {
	case <-w.run:
	case <-time.After(time.Second):
		t.Fatal("webview did not run")
	}
	cancel()
	select {
	case err := <-errCh:
		if err != nil {
			t.Fatalf("run error = %v", err)
		}
	case <-time.After(time.Second):
		t.Fatal("webview was not terminated")
	}
}

func TestRunDefersPreRunTerminationUntilLoopIsReady(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	w := newTestWebView()
	errCh := make(chan error, 1)
	go func() {
		errCh <- run(ctx, Config{Root: t.TempDir(), HTML: []byte("<body></body>")}, func(bool) (webView, error) {
			return w, nil
		})
	}()
	select {
	case <-w.dispatched:
	case <-time.After(time.Second):
		t.Fatal("run loop readiness callback was not queued")
	}
	cancel()
	select {
	case <-w.terminated:
		t.Fatal("terminated before the run loop processed its readiness callback")
	case <-time.After(20 * time.Millisecond):
	}
	close(w.allowDispatch)
	select {
	case err := <-errCh:
		if err != nil {
			t.Fatalf("run error = %v", err)
		}
	case <-time.After(time.Second):
		t.Fatal("webview was not terminated after the run loop became ready")
	}
}

func TestRunWebViewWaitsForTerminationBeforeReturning(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	w := &teardownRaceWebView{
		terminateEntered: make(chan struct{}),
		allowTerminate:   make(chan struct{}),
	}
	done := make(chan struct{})
	go func() {
		runWebView(ctx, w)
		close(done)
	}()
	select {
	case <-w.terminateEntered:
	case <-time.After(time.Second):
		t.Fatal("termination did not start")
	}
	select {
	case <-done:
		t.Fatal("runWebView returned while termination was still running")
	case <-time.After(20 * time.Millisecond):
	}
	close(w.allowTerminate)
	select {
	case <-done:
	case <-time.After(time.Second):
		t.Fatal("runWebView did not return after termination completed")
	}
}

func TestAppBridgeDoesNotReserveSelectedDirectoryNames(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "brera"), []byte("project file"), 0o644); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	w := newTestWebView()
	w.pickPath = root
	close(w.allowDispatch)
	errCh := make(chan error, 1)
	go func() {
		errCh <- run(ctx, Config{HTML: []byte("<body></body>"), Reserved: []string{"brera"}}, func(bool) (webView, error) {
			return w, nil
		})
	}()
	select {
	case <-w.run:
	case <-time.After(time.Second):
		t.Fatal("webview did not run")
	}
	pick, ok := w.bindings["breraDesktopPickDirectory"].(func(string, string, string) (*directoryMount, error))
	if !ok {
		t.Fatal("directory picker was not bound")
	}
	if _, ok := w.bindings["breraDesktopReopenDirectory"].(func(string, string, string, string) (*directoryMount, error)); !ok {
		t.Fatal("remembered directory opener was not bound")
	}
	if _, ok := w.bindings["breraDesktopOpenGame"].(func(string, string, string, string) (*directoryMount, error)); !ok {
		t.Fatal("game directory opener was not bound")
	}
	if _, ok := w.bindings["breraDesktopListExtensions"].(func(string) ([]extensionEntry, error)); !ok {
		t.Fatal("extension library list was not bound")
	}
	if _, ok := w.bindings["breraDesktopReadExtension"].(func(string, string) (string, error)); !ok {
		t.Fatal("extension library reader was not bound")
	}
	if _, ok := w.bindings["breraDesktopInstallExtension"].(func(string, string, string) error); !ok {
		t.Fatal("extension library installer was not bound")
	}
	if _, ok := w.bindings["breraDesktopRemoveExtension"].(func(string, string) error); !ok {
		t.Fatal("extension library remover was not bound")
	}
	begin, ok := w.bindings["breraDesktopBeginPage"].(func(string, string) error)
	if !ok {
		t.Fatal("desktop page lifecycle was not bound")
	}
	endPage, ok := w.bindings["breraDesktopEndPage"].(func(string, string) error)
	if !ok {
		t.Fatal("desktop page lifecycle end was not bound")
	}
	heartbeat, ok := w.bindings["breraDesktopHeartbeat"].(func(string, string) error)
	if !ok {
		t.Fatal("desktop page heartbeat was not bound")
	}
	getMemoryUsage, ok := w.bindings["breraDesktopGetMemoryUsage"].(func(string, string) (string, error))
	if !ok {
		t.Fatal("memory usage was not bound")
	}
	const marker = "__BRERA_DESKTOP_NONCE__=\""
	start := strings.Index(w.init, marker)
	if start < 0 {
		t.Fatal("desktop nonce was not initialized")
	}
	start += len(marker)
	end := strings.Index(w.init[start:], "\"")
	if end < 0 {
		t.Fatal("desktop nonce was malformed")
	}
	nonce := w.init[start : start+end]
	if err := begin("reloaded-page", nonce); err != nil {
		t.Fatal(err)
	}
	if err := heartbeat("reloaded-page", nonce); err != nil {
		t.Fatal(err)
	}
	if _, err := getMemoryUsage(nonce, "stale-page"); err == nil {
		t.Fatal("memory usage accepted a stale page session")
	}
	mount, err := pick("project", nonce, "reloaded-page")
	if err != nil {
		t.Fatal(err)
	}
	response, err := http.Get(mount.URL + "brera")
	if err != nil {
		t.Fatal(err)
	}
	body, readErr := io.ReadAll(response.Body)
	response.Body.Close()
	if readErr != nil || response.StatusCode != http.StatusOK || string(body) != "project file" {
		t.Fatalf("selected brera file = %d %q %v", response.StatusCode, body, readErr)
	}
	if err := endPage("reloaded-page", nonce); err != nil {
		t.Fatal(err)
	}
	cancel()
	select {
	case err := <-errCh:
		if err != nil {
			t.Fatalf("run error = %v", err)
		}
	case <-time.After(time.Second):
		t.Fatal("webview was not terminated")
	}
}

func TestPlayerBridgeCreatesBoundedMemoryUsagePageSession(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	w := newTestWebView()
	close(w.allowDispatch)
	errCh := make(chan error, 1)
	go func() {
		errCh <- run(ctx, Config{Root: t.TempDir(), HTML: []byte("<body></body>")}, func(bool) (webView, error) {
			return w, nil
		})
	}()
	select {
	case <-w.run:
	case <-time.After(time.Second):
		t.Fatal("webview did not run")
	}
	if _, ok := w.bindings["breraDesktopGetMemoryUsage"].(func(string, string) (string, error)); !ok {
		t.Fatal("memory usage was not bound for the player")
	}
	if _, ok := w.bindings["breraDesktopBeginPage"].(func(string, string) error); !ok {
		t.Fatal("page start was not bound for the player")
	}
	if _, ok := w.bindings["breraDesktopEndPage"].(func(string, string) error); !ok {
		t.Fatal("page end was not bound for the player")
	}
	const nonceMarker = `__BRERA_DESKTOP_NONCE__="`
	const sessionMarker = `__BRERA_DESKTOP_PAGE_ID__=String(n)+":"+crypto.randomUUID()`
	if !strings.Contains(w.init, nonceMarker) || !strings.Contains(w.init, sessionMarker) {
		t.Fatalf("player page init is missing the nonce or page session: %s", w.init)
	}
	cancel()
	select {
	case err := <-errCh:
		if err != nil {
			t.Fatalf("run error = %v", err)
		}
	case <-time.After(time.Second):
		t.Fatal("webview was not terminated")
	}
}

func TestPlayerDirectoryIdentityUsesVerifiedRegistry(t *testing.T) {
	root := t.TempDir()
	selected, err := os.Open(root)
	if err != nil {
		t.Fatal(err)
	}
	defer selected.Close()
	if directoryFingerprint(selected) == "" {
		t.Skip("filesystem has no stable directory proof")
	}
	registry := newDirectoryRegistry(filepath.Join(t.TempDir(), "directories.json"))
	identity := stableDirectoryIdentity(root)
	canonical, _, _, err := registry.verifiedAliases(identity, root, selected)
	if err != nil {
		t.Fatal(err)
	}
	player := playerDirectoryIdentity(root, selected.Stat, registry)
	if player.Identity != identity || player.Canonical != canonical || player.Warning != "" {
		t.Fatalf("player identity = %#v, canonical %q", player, canonical)
	}
	different, err := os.Open(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer different.Close()
	player = playerDirectoryIdentity(root, different.Stat, registry)
	if player.Canonical != "" || len(player.Aliases) != 0 {
		t.Fatalf("mismatched server root = %#v", player)
	}
}

func TestAppShutdownDestroysWebViewToCancelDirectoryPicker(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	w := newTestWebView()
	close(w.allowDispatch)
	opened := make(chan struct{})
	w.openDirectory = func(glaze.FileDialogOptions) (string, error) {
		close(opened)
		<-w.destroyed
		return "/games/example", nil
	}
	errCh := make(chan error, 1)
	go func() {
		errCh <- run(ctx, Config{HTML: []byte("<body></body>")}, func(bool) (webView, error) {
			return w, nil
		})
	}()
	select {
	case <-w.run:
	case <-time.After(time.Second):
		t.Fatal("webview did not run")
	}
	pick, ok := w.bindings["breraDesktopPickDirectory"].(func(string, string, string) (*directoryMount, error))
	if !ok {
		t.Fatal("directory picker was not bound")
	}
	begin, ok := w.bindings["breraDesktopBeginPage"].(func(string, string) error)
	if !ok {
		t.Fatal("desktop page lifecycle was not bound")
	}
	const marker = "__BRERA_DESKTOP_NONCE__=\""
	start := strings.Index(w.init, marker)
	if start < 0 {
		t.Fatal("desktop nonce was not initialized")
	}
	start += len(marker)
	end := strings.Index(w.init[start:], "\"")
	if end < 0 {
		t.Fatal("desktop nonce was malformed")
	}
	nonce := w.init[start : start+end]
	if err := begin("page-one", nonce); err != nil {
		t.Fatal(err)
	}
	pickDone := make(chan error, 1)
	go func() {
		_, err := pick("project", nonce, "page-one")
		pickDone <- err
	}()
	select {
	case <-opened:
	case <-time.After(time.Second):
		t.Fatal("directory picker did not open")
	}
	cancel()
	select {
	case <-w.destroyed:
	case <-time.After(time.Second):
		t.Fatal("webview was not destroyed to cancel directory picker")
	}
	select {
	case err := <-pickDone:
		if err == nil {
			t.Fatal("shutdown accepted a pending directory picker")
		}
	case <-time.After(time.Second):
		t.Fatal("directory picker did not stop")
	}
	select {
	case err := <-errCh:
		if err != nil {
			t.Fatalf("run error = %v", err)
		}
	case <-time.After(time.Second):
		t.Fatal("app did not finish after directory picker stopped")
	}
	select {
	case <-w.destroyed:
	default:
		t.Fatal("webview was not destroyed")
	}
}

func TestDesktopShutdownJoinsOperationsBeforeDestroy(t *testing.T) {
	w := newTestWebView()
	b, _ := testBridge(t, "/games/example")
	if !b.startOperation() {
		t.Fatal("operation did not start")
	}
	release := make(chan struct{})
	finished := make(chan struct{})
	go func() {
		<-release
		close(finished)
		b.operationWG.Done()
	}()
	shutdown := make(chan struct{})
	go func() {
		shutdownDesktop(w, b)
		close(shutdown)
	}()
	select {
	case <-w.destroyed:
		t.Fatal("webview was destroyed before operation completed")
	case <-time.After(20 * time.Millisecond):
	}
	close(release)
	select {
	case <-shutdown:
	case <-time.After(time.Second):
		t.Fatal("desktop shutdown did not complete")
	}
	select {
	case <-finished:
	default:
		t.Fatal("operation did not finish before shutdown")
	}
}

func TestRunBindsAndInjectsRestartContext(t *testing.T) {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	w := newTestWebView()
	close(w.allowDispatch)
	restartContext := &RestartContext{
		Project:   RestartSource{Kind: "url", Name: "game", URL: "https://example.test/game/"},
		Restarted: true,
	}
	errCh := make(chan error, 1)
	go func() {
		errCh <- run(ctx, Config{HTML: []byte("<body></body>"), RestartContext: restartContext}, func(bool) (webView, error) {
			return w, nil
		})
	}()
	select {
	case <-w.run:
	case <-time.After(time.Second):
		t.Fatal("webview did not run")
	}
	if _, ok := w.bindings["breraDesktopRestart"].(func(string, string, string) error); !ok {
		t.Fatal("desktop restart was not bound with the expected arguments")
	}
	marker := "globalThis.__BRERA_RESTART_CONTEXT__=Object.freeze({"
	if !strings.Contains(w.init, marker) || !strings.Contains(w.init, "globalThis.location.origin===") {
		t.Fatalf("restart context was not safely initialized: %s", w.init)
	}
	if strings.Index(w.init, marker) > strings.LastIndex(w.init, "}") {
		t.Fatalf("restart context was initialized outside the origin guard: %s", w.init)
	}
	cancel()
	select {
	case err := <-errCh:
		if err != nil {
			t.Fatalf("run error = %v", err)
		}
	case <-time.After(time.Second):
		t.Fatal("webview did not terminate")
	}
}

func TestRunRejectsRestartContextForDifferentDesktopMode(t *testing.T) {
	called := false
	err := run(context.Background(), Config{
		Root:           t.TempDir(),
		HTML:           []byte("<body></body>"),
		RestartContext: &RestartContext{Project: RestartSource{Kind: "url", Name: "game", URL: "https://example.test/"}, Restarted: true},
	}, func(bool) (webView, error) {
		called = true
		return newTestWebView(), nil
	})
	if err == nil || called {
		t.Fatalf("mode mismatch error=%v, created webview=%v", err, called)
	}
}
