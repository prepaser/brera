package desktop

import (
	"bytes"
	"context"
	"errors"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"brera/internal/launcher"

	"github.com/crgimenes/glaze"
)

type fakeMount struct {
	url    string
	mu     sync.Mutex
	closed bool
}

type blockingMount struct {
	url     string
	started chan struct{}
	release <-chan struct{}
}

func (m *blockingMount) URL() string { return m.url }

func (m *blockingMount) Close() error {
	close(m.started)
	<-m.release
	return nil
}

func (m *fakeMount) URL() string {
	return m.url
}

func (m *fakeMount) Close() error {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.closed = true
	return nil
}

func (m *fakeMount) Closed() bool {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.closed
}

func testBridge(t *testing.T, path string) (*bridge, *fakeMount) {
	t.Helper()
	mount := &fakeMount{url: "http://127.0.0.1:1/token/player.html"}
	b, err := newBridge(
		context.Background(),
		"http://127.0.0.1:2",
		nil,
		func(glaze.FileDialogOptions) (string, error) { return path, nil },
	)
	if err != nil {
		t.Fatal(err)
	}
	b.directories = newDirectoryRegistry(filepath.Join(t.TempDir(), "directories.json"))
	b.start = func(string) (mountedServer, error) { return mount, nil }
	b.randomID = func() (string, error) { return "mount-id", nil }
	t.Cleanup(b.close)
	return b, mount
}

func beginPage(t *testing.T, b *bridge, session string) {
	t.Helper()
	if err := b.begin(session, b.nonce); err != nil {
		t.Fatal(err)
	}
}

func waitFor(t *testing.T, condition func() bool) {
	t.Helper()
	deadline := time.Now().Add(time.Second)
	for !condition() {
		if time.Now().After(deadline) {
			t.Fatal("condition was not met")
		}
		time.Sleep(time.Millisecond)
	}
}

func TestBridgeMountLifecycle(t *testing.T) {
	b, mount := testBridge(t, "/games/example")
	beginPage(t, b, "page-one")
	result, err := b.pick("project", b.nonce, "page-one")
	if err != nil {
		t.Fatal(err)
	}
	if result.MountID != "mount-id" || result.URL != "http://127.0.0.1:1/token/" || result.Name != "example" || result.Identity == "" {
		t.Fatalf("unexpected mount: %#v", result)
	}
	if err := b.release(result.MountID, b.nonce); err != nil {
		t.Fatal(err)
	}
	if !mount.Closed() {
		t.Fatal("mount was not closed")
	}
}

func TestBridgeOpenGame(t *testing.T) {
	root := t.TempDir()
	game := filepath.Join(root, "collection", "game")
	if err := os.MkdirAll(game, 0o700); err != nil {
		t.Fatal(err)
	}
	b, _ := testBridge(t, root)
	var id int
	b.randomID = func() (string, error) {
		id++
		return strconv.Itoa(id), nil
	}
	beginPage(t, b, "page-one")
	parent, err := b.pick("project", b.nonce, "page-one")
	if err != nil {
		t.Fatal(err)
	}
	mount, err := b.openGame(b.nonce, "page-one", parent.MountID, "collection/game")
	if err != nil {
		t.Fatal(err)
	}
	if mount.Name != "game" || mount.Identity != stableDirectoryIdentity(game) {
		t.Fatalf("unexpected mount: %+v", mount)
	}
	if got, ok := b.directories.resolve(mount.Identity); !ok || got != game {
		t.Fatalf("game not registered: %q, %v", got, ok)
	}
	for _, path := range []string{"", ".", "../outside", "collection/../game", "/outside", "collection/game/child", `collection\game`} {
		if _, err := b.openGame(b.nonce, "page-one", parent.MountID, path); err == nil {
			t.Errorf("accepted invalid path %q", path)
		}
	}
	if _, err := b.openGame("wrong", "page-one", parent.MountID, "collection/game"); err == nil {
		t.Error("accepted wrong nonce")
	}
	if _, err := b.openGame(b.nonce, "other-page", parent.MountID, "collection/game"); err == nil {
		t.Error("accepted wrong session")
	}
	if _, err := b.openGame(b.nonce, "page-one", "missing", "collection/game"); err == nil {
		t.Error("accepted missing parent")
	}
	outside := t.TempDir()
	if err := os.Symlink(outside, filepath.Join(root, "outside")); err == nil {
		if _, err := b.openGame(b.nonce, "page-one", parent.MountID, "outside"); err == nil {
			t.Error("accepted an external symlink")
		}
	}
	extension, err := b.pick("extension", b.nonce, "page-one")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := b.openGame(b.nonce, "page-one", extension.MountID, "collection/game"); err == nil {
		t.Error("accepted extension mount")
	}
	if err := b.release(parent.MountID, b.nonce); err != nil {
		t.Fatal(err)
	}
	if _, err := b.openGame(b.nonce, "page-one", parent.MountID, "collection/game"); err == nil {
		t.Error("accepted released parent")
	}
}

func TestBridgeMountNameFitsRestartContext(t *testing.T) {
	root := filepath.Join("/games", strings.Repeat("한", 201)+"\n")
	b, _ := testBridge(t, root)
	beginPage(t, b, "page-one")
	result, err := b.pick("project", b.nonce, "page-one")
	if err != nil {
		t.Fatal(err)
	}
	if result == nil || result.Identity == "" {
		t.Fatalf("unexpected mount: %#v", result)
	}
	if result.Name == filepath.Base(root) || hasControl(result.Name) || strings.TrimSpace(result.Name) == "" {
		t.Fatalf("mount name was not normalized: %q", result.Name)
	}
	context := RestartContext{
		Project: RestartSource{Kind: "desktop", Name: result.Name, Identity: result.Identity},
	}
	if _, err := marshalRestartContext(context); err != nil {
		t.Fatalf("normalized mount name cannot be restarted: %v", err)
	}
}

func TestBridgeKeepsMountWhenDirectoryRegistryCannotPersist(t *testing.T) {
	b, mount := testBridge(t, "/games/example")
	registryPath := filepath.Join(t.TempDir(), "directories.json")
	if err := os.Mkdir(registryPath, 0o700); err != nil {
		t.Fatal(err)
	}
	b.directories = newDirectoryRegistry(registryPath)
	beginPage(t, b, "page-one")
	result, err := b.pick("project", b.nonce, "page-one")
	if err != nil {
		t.Fatal(err)
	}
	if result == nil || result.Warning != directoryRegistryWarning {
		t.Fatalf("warning = %q, want %q", result.Warning, directoryRegistryWarning)
	}
	if _, ok := b.directories.resolve(result.Identity); !ok {
		t.Fatal("selected directory was not retained for the session")
	}
	if err := b.release(result.MountID, b.nonce); err != nil {
		t.Fatal(err)
	}
	if !mount.Closed() {
		t.Fatal("mount was not closed")
	}
}

func TestBridgeWarnsWhenDirectoryPathIsNotUTF8(t *testing.T) {
	if runtime.GOOS != "linux" {
		t.Skip("fixture requires a filesystem with non-UTF-8 names")
	}
	root := filepath.Join(t.TempDir(), string([]byte{'g', 0xff}))
	if err := os.Mkdir(root, 0o700); err != nil {
		t.Fatal(err)
	}
	b, _ := testBridge(t, root)
	beginPage(t, b, "page-one")
	result, err := b.pick("project", b.nonce, "page-one")
	if err != nil {
		t.Fatal(err)
	}
	if result == nil || !strings.Contains(result.Warning, "non-UTF-8") || !strings.Contains(result.Warning, "Rename") {
		t.Fatalf("expected an actionable directory-history warning, got %#v", result)
	}
	if _, ok := b.directories.resolve(result.Identity); ok {
		t.Fatal("invalid UTF-8 directory was stored in history")
	}
}

func TestStableDirectoryIdentity(t *testing.T) {
	root := t.TempDir()
	if first, second := stableDirectoryIdentity(root), stableDirectoryIdentity(root); first != second {
		t.Fatalf("identity changed for same directory: %q != %q", first, second)
	}
	if stableDirectoryIdentity(filepath.Join(root, "other")) == stableDirectoryIdentity(root) {
		t.Fatal("different directories share an identity")
	}
}

func TestBridgeMountKeepsSelectedSymlinkTarget(t *testing.T) {
	parent := t.TempDir()
	first := filepath.Join(parent, "first")
	second := filepath.Join(parent, "second")
	for _, root := range []string{first, second} {
		if err := os.Mkdir(root, 0o700); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.WriteFile(filepath.Join(first, "MAIN.ERB"), []byte("first"), 0o600); err != nil {
		t.Fatal(err)
	}
	link := filepath.Join(parent, "selected")
	if err := os.Symlink(first, link); err != nil {
		t.Skipf("symlinks unavailable: %v", err)
	}
	b, _ := testBridge(t, link)
	beginPage(t, b, "page")
	b.start = func(root string) (mountedServer, error) {
		server, err := launcher.Start(context.Background(), launcher.Config{Root: root, HTML: []byte("x"), WindowOwned: true})
		if err != nil {
			return nil, err
		}
		replacement := filepath.Join(parent, "replacement")
		if err := os.Symlink(second, replacement); err != nil {
			server.Close()
			return nil, err
		}
		if err := os.Rename(replacement, link); err != nil {
			server.Close()
			return nil, err
		}
		return server, nil
	}
	mount, err := b.pick("project", b.nonce, "page")
	if err != nil {
		t.Fatal(err)
	}
	response, err := http.Get(mount.URL + "MAIN.ERB")
	if err != nil {
		t.Fatal(err)
	}
	body, err := io.ReadAll(response.Body)
	response.Body.Close()
	if err != nil || string(body) != "first" {
		t.Fatalf("mounted content = %q, %v", body, err)
	}
	remembered, ok := b.directories.resolve(mount.Identity)
	if mount.Name != "selected" || mount.Identity != stableDirectoryIdentity(first) || !ok || remembered != first {
		t.Fatalf("inconsistent selected directory: mount=%+v remembered=%q", mount, remembered)
	}
}

func TestBridgeRejectsReplacedCanonicalDirectory(t *testing.T) {
	parent := t.TempDir()
	root := filepath.Join(parent, "game")
	if err := os.Mkdir(root, 0o700); err != nil {
		t.Fatal(err)
	}
	b, _ := testBridge(t, root)
	beginPage(t, b, "page")
	mount := &fakeMount{url: "http://127.0.0.1:1/token/player.html"}
	b.start = func(string) (mountedServer, error) {
		if err := os.Rename(root, filepath.Join(parent, "old")); err != nil {
			return nil, err
		}
		if err := os.Mkdir(root, 0o700); err != nil {
			return nil, err
		}
		return mount, nil
	}
	if _, err := b.pick("project", b.nonce, "page"); err == nil {
		t.Fatal("accepted a replaced directory")
	}
	if !mount.Closed() {
		t.Fatal("rejected mount was not closed")
	}
}

func TestBridgeRejectsMountOpenedDuringDirectoryReplacement(t *testing.T) {
	parent := t.TempDir()
	root := filepath.Join(parent, "game")
	old := filepath.Join(parent, "old")
	if err := os.Mkdir(root, 0o700); err != nil {
		t.Fatal(err)
	}
	b, _ := testBridge(t, root)
	beginPage(t, b, "page")
	b.start = func(root string) (mountedServer, error) {
		if err := os.Rename(root, old); err != nil {
			return nil, err
		}
		if err := os.Mkdir(root, 0o700); err != nil {
			return nil, err
		}
		server, err := launcher.Start(context.Background(), launcher.Config{Root: root, HTML: []byte("x"), WindowOwned: true})
		if err != nil {
			return nil, err
		}
		if err := os.Remove(root); err != nil {
			server.Close()
			return nil, err
		}
		if err := os.Rename(old, root); err != nil {
			server.Close()
			return nil, err
		}
		return server, nil
	}
	if _, err := b.pick("project", b.nonce, "page"); err == nil {
		t.Fatal("accepted a server opened on a different directory")
	}
}

func TestBridgeRememberedDirectorySurvivesRestart(t *testing.T) {
	root := t.TempDir()
	registryPath := filepath.Join(t.TempDir(), "directories.json")
	b, mount := testBridge(t, root)
	b.directories = newDirectoryRegistry(registryPath)
	beginPage(t, b, "page-one")
	selected, err := b.pick("project", b.nonce, "page-one")
	if err != nil {
		t.Fatal(err)
	}
	if selected.Identity != stableDirectoryIdentity(root) {
		t.Fatalf("identity = %q", selected.Identity)
	}
	if _, ok := b.directories.resolve(selected.Identity); !ok {
		t.Fatal("picker did not remember the selected directory")
	}
	b.close()

	b2, err := newBridge(context.Background(), "http://127.0.0.1:2", nil, func(glaze.FileDialogOptions) (string, error) {
		return "", errors.New("picker should not open")
	})
	if err != nil {
		t.Fatal(err)
	}
	defer b2.close()
	b2.directories = newDirectoryRegistry(registryPath)
	reopened := &fakeMount{url: "http://127.0.0.1:3/reopened/player.html"}
	b2.start = func(string) (mountedServer, error) { return reopened, nil }
	b2.randomID = func() (string, error) { return "reopened-id", nil }
	beginPage(t, b2, "page-two")
	result, err := b2.reopen("project", b2.nonce, "page-two", selected.Identity)
	if err != nil {
		t.Fatal(err)
	}
	if result.MountID != "reopened-id" || result.Identity != selected.Identity {
		t.Fatalf("unexpected reopened mount: %#v", result)
	}
	if !mount.Closed() {
		t.Fatal("first mount was not released")
	}
}

func TestBridgeReopenRejectsUnknownMissingAndStaleDirectories(t *testing.T) {
	root := t.TempDir()
	b, _ := testBridge(t, root)
	b.directories = newDirectoryRegistry(filepath.Join(t.TempDir(), "directories.json"))
	beginPage(t, b, "page-one")
	if _, err := b.reopen("project", b.nonce, "page-one", "native-path:forged"); err == nil {
		t.Fatal("reopened an unknown directory identity")
	}
	identity := stableDirectoryIdentity(root)
	if err := b.directories.remember(identity, root); err != nil {
		t.Fatal(err)
	}
	if err := os.Remove(root); err != nil {
		t.Fatal(err)
	}
	if _, err := b.reopen("project", b.nonce, "page-one", identity); err == nil {
		t.Fatal("reopened a missing directory")
	}
	if _, err := b.reopen("project", b.nonce, "page-two", identity); err == nil {
		t.Fatal("reopened a stale page session")
	}
}

func TestBridgeBeginPageReleasesPreviousMounts(t *testing.T) {
	b, old := testBridge(t, "/games/old")
	beginPage(t, b, "page-zero")
	if _, err := b.pick("project", b.nonce, "page-zero"); err != nil {
		t.Fatal(err)
	}
	if err := b.begin("page-one", b.nonce); err != nil {
		t.Fatal(err)
	}
	waitFor(t, old.Closed)

	stale := &fakeMount{url: "http://127.0.0.1:1/stale/player.html"}
	selected := make(chan struct{})
	continuePick := make(chan struct{})
	b.pickDir = func(glaze.FileDialogOptions) (string, error) {
		close(selected)
		<-continuePick
		return "/games/stale", nil
	}
	b.start = func(string) (mountedServer, error) { return stale, nil }
	type pickResult struct {
		mount *directoryMount
		err   error
	}
	done := make(chan pickResult, 1)
	go func() {
		mount, err := b.pick("project", b.nonce, "page-one")
		done <- pickResult{mount, err}
	}()
	select {
	case <-selected:
	case <-time.After(time.Second):
		t.Fatal("picker did not start")
	}
	if err := b.begin("page-two", b.nonce); err != nil {
		t.Fatal(err)
	}
	close(continuePick)
	select {
	case result := <-done:
		if result.err == nil || result.mount != nil {
			t.Fatalf("stale picker result = %#v, %v", result.mount, result.err)
		}
	case <-time.After(time.Second):
		t.Fatal("stale picker did not return")
	}
	if !stale.Closed() {
		t.Fatal("stale picker mount was not closed")
	}

	active := &fakeMount{url: "http://127.0.0.1:1/active/player.html"}
	b.pickDir = func(glaze.FileDialogOptions) (string, error) { return "/games/active", nil }
	b.start = func(string) (mountedServer, error) { return active, nil }
	if _, err := b.pick("project", b.nonce, "page-two"); err != nil {
		t.Fatal(err)
	}
	if err := b.end("page-one", b.nonce); err != nil {
		t.Fatal(err)
	}
	if active.Closed() {
		t.Fatal("old page end closed the current page mount")
	}
	if err := b.end("page-two", b.nonce); err != nil {
		t.Fatal(err)
	}
	waitFor(t, active.Closed)
}

func TestBridgeBeginPageKeepsCurrentSessionMounts(t *testing.T) {
	b, mount := testBridge(t, "/games/example")
	now := time.Date(2026, time.August, 30, 12, 0, 0, 0, time.UTC)
	b.now = func() time.Time { return now }
	beginPage(t, b, "page-one")
	if _, err := b.pick("project", b.nonce, "page-one"); err != nil {
		t.Fatal(err)
	}

	now = now.Add(time.Minute)
	if err := b.begin("page-one", b.nonce); err != nil {
		t.Fatal(err)
	}
	if mount.Closed() {
		t.Fatal("same page begin closed its mount")
	}
	b.mu.Lock()
	seen := b.seen
	b.mu.Unlock()
	if !seen.Equal(now) {
		t.Fatalf("same page begin did not renew lease: got %v want %v", seen, now)
	}
}

func TestBridgeRejectsRetiredPageBegin(t *testing.T) {
	b, _ := testBridge(t, "/games/example")
	beginPage(t, b, "page-old")
	if err := b.begin("page-new", b.nonce); err != nil {
		t.Fatal(err)
	}
	if err := b.begin("page-old", b.nonce); err == nil || !strings.Contains(err.Error(), "retired") {
		t.Fatalf("retired begin error = %v", err)
	}
	if err := b.heartbeat("page-new", b.nonce); err != nil {
		t.Fatalf("current session lost after delayed begin: %v", err)
	}
}

func TestBridgeRejectsDelayedDocumentBegin(t *testing.T) {
	for _, player := range []bool{false, true} {
		b, _ := testBridge(t, "")
		b.playerMode = player
		if err := b.begin("2:new", b.nonce); err != nil {
			t.Fatal(err)
		}
		if err := b.begin("1:old", b.nonce); err == nil || !strings.Contains(err.Error(), "generation is stale") {
			t.Fatalf("delayed begin = %v", err)
		}
		if err := b.heartbeat("2:new", b.nonce); err != nil {
			t.Fatalf("current document heartbeat = %v", err)
		}
		if !player {
			if err := b.begin("2:rotated", b.nonce); err != nil {
				t.Fatalf("same-document rotation = %v", err)
			}
			if err := b.begin("2:new", b.nonce); err == nil || !strings.Contains(err.Error(), "BRERA_DESKTOP_PAGE_RETIRED") {
				t.Fatalf("retired session = %v", err)
			}
		}
	}
}

func TestBridgeCancelAndValidation(t *testing.T) {
	b, _ := testBridge(t, "")
	beginPage(t, b, "page-one")
	result, err := b.pick("extension", b.nonce, "page-one")
	if err != nil || result != nil {
		t.Fatalf("cancel returned %#v, %v", result, err)
	}
	if _, err := b.pick("other", b.nonce, "page-one"); err == nil {
		t.Fatal("invalid kind accepted")
	}
	if _, err := b.pick("project", "wrong", "page-one"); err == nil {
		t.Fatal("invalid nonce accepted")
	}
}

func TestBridgeRejectsPickWithoutCurrentPageSession(t *testing.T) {
	b, _ := testBridge(t, "/games/example")
	if _, err := b.pick("project", b.nonce, "page-one"); err == nil {
		t.Fatal("pick without an active page session was accepted")
	}
	beginPage(t, b, "page-one")
	if _, err := b.pick("project", b.nonce, ""); err == nil {
		t.Fatal("pick without a page session was accepted")
	}
	if _, err := b.pick("project", b.nonce, "page-two"); err == nil {
		t.Fatal("pick for another page session was accepted")
	}
}

func TestBridgeExpiresLostPageSession(t *testing.T) {
	b, mount := testBridge(t, "/games/example")
	b.lease = time.Second
	b.grace = time.Second
	beginPage(t, b, "page-one")
	if _, err := b.pick("project", b.nonce, "page-one"); err != nil {
		t.Fatal(err)
	}
	overdue := b.now().Add(b.lease)
	b.expire(overdue)
	if mount.Closed() {
		t.Fatal("page mount expired without a recovery grace period")
	}
	b.expire(overdue.Add(b.grace))
	waitFor(t, mount.Closed)
	if err := b.heartbeat("page-one", b.nonce); err == nil || !strings.Contains(err.Error(), "BRERA_DESKTOP_PAGE_EXPIRED") {
		t.Fatalf("expired page heartbeat = %v", err)
	}
	if _, err := b.pick("project", b.nonce, "page-one"); err == nil {
		t.Fatal("expired page session accepted a pick")
	}
	beginPage(t, b, "page-two")
	if err := b.heartbeat("page-one", b.nonce); err == nil || !strings.Contains(err.Error(), "BRERA_DESKTOP_PAGE_CHANGED") {
		t.Fatalf("superseded page heartbeat = %v", err)
	}
}

func TestBridgeHeartbeatRecoversAfterSuspend(t *testing.T) {
	b, mount := testBridge(t, "/games/example")
	started := time.Unix(1, 0)
	now := started
	b.now = func() time.Time { return now }
	beginPage(t, b, "page-one")
	if _, err := b.pick("project", b.nonce, "page-one"); err != nil {
		t.Fatal(err)
	}
	now = started.Add(time.Hour)
	b.expire(now)
	if mount.Closed() {
		t.Fatal("suspended page mount expired before recovery heartbeat")
	}
	if err := b.heartbeat("page-one", b.nonce); err != nil {
		t.Fatal(err)
	}
	b.expire(now.Add(b.grace))
	if mount.Closed() {
		t.Fatal("recovery heartbeat did not clear pending expiry")
	}
}

func TestBridgeDelayedHeartbeatKeepsPageSession(t *testing.T) {
	b, mount := testBridge(t, "/games/example")
	started := time.Unix(1, 0)
	now := started
	b.now = func() time.Time { return now }
	beginPage(t, b, "page-one")
	if _, err := b.pick("project", b.nonce, "page-one"); err != nil {
		t.Fatal(err)
	}
	now = started.Add(9 * time.Minute)
	b.expire(now)
	if mount.Closed() {
		t.Fatal("background-throttled page mount expired before the lease")
	}
	if err := b.heartbeat("page-one", b.nonce); err != nil {
		t.Fatal(err)
	}
	now = started.Add(18 * time.Minute)
	b.expire(now)
	if mount.Closed() {
		t.Fatal("delayed heartbeat did not renew the page lease")
	}
}

func TestBridgeCloseWaitsForDirectoryPickerShutdown(t *testing.T) {
	b, _ := testBridge(t, "/games/example")
	beginPage(t, b, "page-one")
	opened := make(chan struct{})
	release := make(chan struct{})
	b.pickDir = func(glaze.FileDialogOptions) (string, error) {
		close(opened)
		<-release
		return "/games/example", nil
	}
	done := make(chan error, 1)
	go func() {
		_, err := b.pick("project", b.nonce, "page-one")
		done <- err
	}()
	select {
	case <-opened:
	case <-time.After(time.Second):
		t.Fatal("directory picker did not open")
	}
	closed := make(chan struct{})
	go func() {
		b.close()
		close(closed)
	}()
	select {
	case <-closed:
		t.Fatal("bridge closed while directory picker was still running")
	case <-time.After(20 * time.Millisecond):
	}
	close(release)
	select {
	case err := <-done:
		if err == nil {
			t.Fatal("closed bridge accepted a pending directory picker")
		}
	case <-time.After(time.Second):
		t.Fatal("directory picker did not stop")
	}
	select {
	case <-closed:
	case <-time.After(time.Second):
		t.Fatal("bridge did not join directory picker")
	}
}

func TestBridgeAllowsOnlyOneDirectoryPicker(t *testing.T) {
	b, _ := testBridge(t, "/games/example")
	beginPage(t, b, "page-one")
	opened := make(chan struct{})
	release := make(chan struct{})
	var calls int
	var mu sync.Mutex
	b.pickDir = func(glaze.FileDialogOptions) (string, error) {
		mu.Lock()
		calls++
		mu.Unlock()
		close(opened)
		<-release
		return "/games/example", nil
	}
	firstDone := make(chan error, 1)
	go func() {
		_, err := b.pick("project", b.nonce, "page-one")
		firstDone <- err
	}()
	select {
	case <-opened:
	case <-time.After(time.Second):
		t.Fatal("first directory picker did not open")
	}
	if _, err := b.pick("extension", b.nonce, "page-one"); err == nil || !strings.Contains(err.Error(), "busy") {
		t.Fatalf("second picker error = %v, want busy", err)
	}
	mu.Lock()
	gotCalls := calls
	mu.Unlock()
	if gotCalls != 1 {
		t.Fatalf("picker calls = %d, want 1", gotCalls)
	}
	close(release)
	if err := <-firstDone; err != nil {
		t.Fatal(err)
	}
}

func TestBridgeDoesNotExposeSelectedPathInMountErrors(t *testing.T) {
	b, _ := testBridge(t, "/private/game")
	beginPage(t, b, "page-one")
	b.start = func(string) (mountedServer, error) {
		return nil, errors.New("open /private/game: permission denied")
	}
	_, err := b.pick("project", b.nonce, "page-one")
	if err == nil || strings.Contains(err.Error(), "/private/game") {
		t.Fatalf("unsafe mount error: %v", err)
	}
}

func TestBridgeClosesMounts(t *testing.T) {
	b, mount := testBridge(t, "/games/example")
	beginPage(t, b, "page-one")
	if _, err := b.pick("project", b.nonce, "page-one"); err != nil {
		t.Fatal(err)
	}
	b.close()
	waitFor(t, mount.Closed)
	if _, err := b.pick("project", b.nonce, "page-one"); err == nil {
		t.Fatal("closed bridge accepted a mount")
	}
}

func TestBridgeShutdownTracksInFlightRelease(t *testing.T) {
	b, _ := testBridge(t, "/games/example")
	release := make(chan struct{})
	mount := &blockingMount{
		url:     "http://127.0.0.1:1/release/player.html",
		started: make(chan struct{}),
		release: release,
	}
	b.mounts = map[string]mountedServer{"release": mount}
	released := make(chan struct{})
	go func() {
		_ = b.release("release", b.nonce)
		close(released)
	}()
	select {
	case <-mount.started:
	case <-time.After(time.Second):
		t.Fatal("mount release did not start")
	}
	closed := make(chan struct{})
	go func() {
		b.close()
		close(closed)
	}()
	select {
	case <-closed:
		t.Fatal("bridge shutdown outlived an active release callback")
	case <-time.After(20 * time.Millisecond):
	}
	close(release)
	for name, done := range map[string]<-chan struct{}{"release": released, "bridge": closed} {
		select {
		case <-done:
		case <-time.After(time.Second):
			t.Fatalf("%s did not finish", name)
		}
	}
}

func TestBridgeShutdownTracksInFlightPageTransition(t *testing.T) {
	b, _ := testBridge(t, "/games/example")
	beginPage(t, b, "page-one")
	release := make(chan struct{})
	mount := &blockingMount{
		url:     "http://127.0.0.1:1/transition/player.html",
		started: make(chan struct{}),
		release: release,
	}
	b.mounts = map[string]mountedServer{"transition": mount}
	transitioned := make(chan error, 1)
	go func() { transitioned <- b.begin("page-two", b.nonce) }()
	select {
	case <-mount.started:
	case <-time.After(time.Second):
		t.Fatal("page transition did not start mount closure")
	}
	b.stop()
	joined := make(chan struct{})
	go func() {
		b.waitForOperations()
		close(joined)
	}()
	select {
	case <-joined:
		t.Fatal("page transition operation was not tracked")
	case <-time.After(20 * time.Millisecond):
	}
	close(release)
	if err := <-transitioned; err != nil {
		t.Fatal(err)
	}
	select {
	case <-joined:
	case <-time.After(time.Second):
		t.Fatal("page transition operation was not joined")
	}
}

func TestBridgeClosesMountsConcurrently(t *testing.T) {
	b, _ := testBridge(t, "/games/example")
	release := make(chan struct{})
	defer func() {
		select {
		case <-release:
		default:
			close(release)
		}
	}()
	first := &blockingMount{
		url:     "http://127.0.0.1:1/first/player.html",
		started: make(chan struct{}),
		release: release,
	}
	second := &blockingMount{
		url:     "http://127.0.0.1:1/second/player.html",
		started: make(chan struct{}),
		release: release,
	}
	b.mounts = map[string]mountedServer{"first": first, "second": second}
	closed := make(chan struct{})
	go func() {
		b.close()
		close(closed)
	}()
	for _, mount := range []*blockingMount{first, second} {
		select {
		case <-mount.started:
		case <-time.After(time.Second):
			t.Fatal("bridge waited for another mount close")
		}
	}
	select {
	case <-closed:
		t.Fatal("bridge returned before mount closures completed")
	default:
	}
	close(release)
	select {
	case <-closed:
	case <-time.After(time.Second):
		t.Fatal("bridge did not return after mount closures completed")
	}
}

func TestBridgeMountClosureWaitIsBounded(t *testing.T) {
	b, _ := testBridge(t, "/games/example")
	release := make(chan struct{})
	mount := &blockingMount{
		url:     "http://127.0.0.1:1/blocked/player.html",
		started: make(chan struct{}),
		release: release,
	}
	b.closeWait = 20 * time.Millisecond
	b.mounts = map[string]mountedServer{"blocked": mount}
	closed := make(chan struct{})
	go func() {
		b.close()
		close(closed)
	}()
	select {
	case <-mount.started:
	case <-time.After(time.Second):
		t.Fatal("mount closure did not start")
	}
	select {
	case <-closed:
	case <-time.After(time.Second):
		close(release)
		t.Fatal("bridge mount closure wait was not bounded")
	}
	close(release)
}

func TestBridgeMountServesWebDAVWithCORS(t *testing.T) {
	root := t.TempDir()
	const origin = "http://127.0.0.1:2"
	b, err := newBridge(context.Background(), origin, nil, func(glaze.FileDialogOptions) (string, error) {
		return root, nil
	})
	if err != nil {
		t.Fatal(err)
	}
	b.directories = newDirectoryRegistry(filepath.Join(t.TempDir(), "directories.json"))
	t.Cleanup(b.close)
	beginPage(t, b, "page-one")
	mount, err := b.pick("project", b.nonce, "page-one")
	if err != nil {
		t.Fatal(err)
	}
	request, err := http.NewRequest(http.MethodPut, mount.URL+"save.txt", bytes.NewBufferString("saved"))
	if err != nil {
		t.Fatal(err)
	}
	request.Header.Set("Origin", origin)
	response, err := http.DefaultClient.Do(request)
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	if response.StatusCode != http.StatusCreated {
		body, _ := io.ReadAll(response.Body)
		t.Fatalf("PUT status = %d: %s", response.StatusCode, body)
	}
	if response.Header.Get("Access-Control-Allow-Origin") != origin {
		t.Fatalf("CORS origin = %q", response.Header.Get("Access-Control-Allow-Origin"))
	}
	data, err := os.ReadFile(filepath.Join(root, "save.txt"))
	if err != nil {
		t.Fatal(err)
	}
	if string(data) != "saved" {
		t.Fatalf("saved data = %q", data)
	}
	preflight, err := http.NewRequest(http.MethodOptions, mount.URL+"save.txt", nil)
	if err != nil {
		t.Fatal(err)
	}
	preflight.Header.Set("Origin", origin)
	response, err = http.DefaultClient.Do(preflight)
	if err != nil {
		t.Fatal(err)
	}
	defer response.Body.Close()
	if response.StatusCode != http.StatusNoContent || response.Header.Get("Access-Control-Allow-Origin") != origin {
		t.Fatalf("preflight = %d, CORS origin = %q", response.StatusCode, response.Header.Get("Access-Control-Allow-Origin"))
	}
}
