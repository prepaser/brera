package desktop

import (
	"bufio"
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

const quickTestKey = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"

func quickTestBridge(directory, session, nonce string) *bridge {
	return &bridge{
		nonce: nonce, session: session, quick: &quickStore{directory: directory},
		retired: make(map[string]struct{}), mounts: make(map[string]mountedServer),
		closeWait: 5 * time.Second,
	}
}

func waitForQuickLock(t *testing.T, b *bridge, session, nonce string) string {
	t.Helper()
	deadline := time.Now().Add(5 * time.Second)
	for time.Now().Before(deadline) {
		token, err := b.tryLockQuickSave(quickTestKey, session, nonce)
		if err != nil {
			t.Fatal(err)
		}
		if token != "" {
			return token
		}
		time.Sleep(10 * time.Millisecond)
	}
	t.Fatal("quick-save transaction lock was not released")
	return ""
}

func assertQuickLockBusy(t *testing.T, b *bridge, session, nonce string) {
	t.Helper()
	type result struct {
		token string
		err   error
	}
	ready := make(chan result, 1)
	go func() {
		token, err := b.tryLockQuickSave(quickTestKey, session, nonce)
		ready <- result{token, err}
	}()
	select {
	case got := <-ready:
		if got.token != "" {
			_ = b.unlockQuickSave(got.token, session, nonce)
		}
		if got.err != nil || got.token != "" {
			t.Fatalf("contended quick-save lock = %q, %v", got.token, got.err)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("contended quick-save lock blocked")
	}
}

func TestQuickTransactionPageOwnership(t *testing.T) {
	directory := t.TempDir()
	first := quickTestBridge(directory, "page-a", "nonce-a")
	second := quickTestBridge(directory, "page-b", "nonce-b")
	token := waitForQuickLock(t, first, "page-a", "nonce-a")
	assertQuickLockBusy(t, second, "page-b", "nonce-b")
	if err := first.writeQuickSave(quickTestKey, "b2xk", true, token, "page-b", "nonce-a"); err == nil {
		t.Fatal("accepted a lock from another page")
	}
	if err := first.writeQuickSave(quickTestKey, "b2xk", true, token, "page-a", "nonce-a"); err != nil {
		t.Fatal(err)
	}
	journal := `{"version":1,"token":"pending"}`
	if err := first.writeQuickSaveJournal(quickTestKey, journal, token, "page-a", "nonce-a"); err != nil {
		t.Fatal(err)
	}
	if err := first.end("page-a", "nonce-a"); err != nil {
		t.Fatal(err)
	}
	next := waitForQuickLock(t, second, "page-b", "nonce-b")
	if err := first.writeQuickSaveJournal(quickTestKey, journal, token, "page-a", "nonce-a"); err == nil {
		t.Fatal("retired page modified the journal")
	}
	if finalized, err := second.finalizeQuickSave(quickTestKey, journal, next, "page-b", "nonce-b"); err != nil || !finalized {
		t.Fatalf("recovering journal = %v, %v", finalized, err)
	}
	if data, err := second.quick.read(quickTestKey); err != nil || data != "b2xk" {
		t.Fatalf("recovered payload = %q, %v", data, err)
	}
	if err := second.unlockQuickSave(next, "page-b", "nonce-b"); err != nil {
		t.Fatal(err)
	}
}

type quickBlockingMount struct {
	started chan struct{}
	release chan struct{}
}

type quickDrainingMount struct {
	done chan struct{}
}

func (m *quickDrainingMount) URL() string           { return "" }
func (m *quickDrainingMount) Close() error          { return context.DeadlineExceeded }
func (m *quickDrainingMount) Done() <-chan struct{} { return m.done }

func TestQuickTransactionWaitsForHandlersAfterCloseTimeout(t *testing.T) {
	directory := t.TempDir()
	first := quickTestBridge(directory, "page-a", "nonce-a")
	second := quickTestBridge(directory, "page-b", "nonce-b")
	mount := &quickDrainingMount{done: make(chan struct{})}
	first.mounts["mount"] = mount
	waitForQuickLock(t, first, "page-a", "nonce-a")
	if err := first.end("page-a", "nonce-a"); err != nil {
		t.Fatal(err)
	}
	assertQuickLockBusy(t, second, "page-b", "nonce-b")
	close(mount.done)
	token := waitForQuickLock(t, second, "page-b", "nonce-b")
	if err := second.unlockQuickSave(token, "page-b", "nonce-b"); err != nil {
		t.Fatal(err)
	}
}

func (m *quickBlockingMount) URL() string { return "" }
func (m *quickBlockingMount) Close() error {
	close(m.started)
	<-m.release
	return nil
}

func TestQuickTransactionWaitsForMountDrain(t *testing.T) {
	directory := t.TempDir()
	first := quickTestBridge(directory, "page-a", "nonce-a")
	second := quickTestBridge(directory, "page-b", "nonce-b")
	mount := &quickBlockingMount{started: make(chan struct{}), release: make(chan struct{})}
	first.mounts["mount"] = mount
	waitForQuickLock(t, first, "page-a", "nonce-a")
	ended := make(chan error, 1)
	go func() { ended <- first.end("page-a", "nonce-a") }()
	select {
	case <-mount.started:
	case <-time.After(5 * time.Second):
		t.Fatal("mount did not begin closing")
	}
	assertQuickLockBusy(t, second, "page-b", "nonce-b")
	close(mount.release)
	if err := <-ended; err != nil {
		t.Fatal(err)
	}
	token := waitForQuickLock(t, second, "page-b", "nonce-b")
	if err := second.unlockQuickSave(token, "page-b", "nonce-b"); err != nil {
		t.Fatal(err)
	}
}

func TestQuickTransactionWaitsForReleasedMount(t *testing.T) {
	directory := t.TempDir()
	first := quickTestBridge(directory, "page-a", "nonce-a")
	second := quickTestBridge(directory, "page-b", "nonce-b")
	mount := &quickBlockingMount{started: make(chan struct{}), release: make(chan struct{})}
	first.mounts["mount"] = mount
	waitForQuickLock(t, first, "page-a", "nonce-a")
	released := make(chan error, 1)
	go func() { released <- first.release("mount", "nonce-a") }()
	<-mount.started
	if err := first.end("page-a", "nonce-a"); err != nil {
		t.Fatal(err)
	}
	assertQuickLockBusy(t, second, "page-b", "nonce-b")
	close(mount.release)
	if err := <-released; err != nil {
		t.Fatal(err)
	}
	token := waitForQuickLock(t, second, "page-b", "nonce-b")
	if err := second.unlockQuickSave(token, "page-b", "nonce-b"); err != nil {
		t.Fatal(err)
	}
}

func TestQuickTransactionWaitsForReleasedMountAfterCloseTimeout(t *testing.T) {
	directory := t.TempDir()
	first := quickTestBridge(directory, "page-a", "nonce-a")
	second := quickTestBridge(directory, "page-b", "nonce-b")
	mount := &quickDrainingMount{done: make(chan struct{})}
	first.mounts["mount"] = mount
	waitForQuickLock(t, first, "page-a", "nonce-a")
	if err := first.release("mount", "nonce-a"); !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("mount close = %v", err)
	}
	if err := first.end("page-a", "nonce-a"); err != nil {
		t.Fatal(err)
	}
	assertQuickLockBusy(t, second, "page-b", "nonce-b")
	close(mount.done)
	token := waitForQuickLock(t, second, "page-b", "nonce-b")
	if err := second.unlockQuickSave(token, "page-b", "nonce-b"); err != nil {
		t.Fatal(err)
	}
}

func TestQuickTransactionDoesNotWaitForEarlierPageMount(t *testing.T) {
	directory := t.TempDir()
	first := quickTestBridge(directory, "page-a", "nonce-a")
	first.now = time.Now
	second := quickTestBridge(directory, "page-c", "nonce-c")
	mount := &quickBlockingMount{started: make(chan struct{}), release: make(chan struct{})}
	first.mounts["mount"] = mount
	released := make(chan error, 1)
	go func() { released <- first.release("mount", "nonce-a") }()
	<-mount.started
	defer func() { close(mount.release); <-released }()
	if err := first.end("page-a", "nonce-a"); err != nil {
		t.Fatal(err)
	}
	if err := first.begin("page-b", "nonce-a"); err != nil {
		t.Fatal(err)
	}
	waitForQuickLock(t, first, "page-b", "nonce-a")
	if err := first.end("page-b", "nonce-a"); err != nil {
		t.Fatal(err)
	}
	token := waitForQuickLock(t, second, "page-c", "nonce-c")
	if err := second.unlockQuickSave(token, "page-c", "nonce-c"); err != nil {
		t.Fatal(err)
	}
}

func TestQuickTransactionWaitsForNativeMutation(t *testing.T) {
	directory := t.TempDir()
	first := quickTestBridge(directory, "page-a", "nonce-a")
	second := quickTestBridge(directory, "page-b", "nonce-b")
	token := waitForQuickLock(t, first, "page-a", "nonce-a")
	started := make(chan struct{})
	release := make(chan struct{})
	finished := make(chan error, 1)
	go func() {
		finished <- first.withQuickSaveLock(quickTestKey, token, "page-a", "nonce-a", func() error {
			close(started)
			<-release
			return nil
		})
	}()
	<-started
	if err := first.end("page-a", "nonce-a"); err != nil {
		t.Fatal(err)
	}
	assertQuickLockBusy(t, second, "page-b", "nonce-b")
	close(release)
	if err := <-finished; err != nil {
		t.Fatal(err)
	}
	next := waitForQuickLock(t, second, "page-b", "nonce-b")
	if err := second.unlockQuickSave(next, "page-b", "nonce-b"); err != nil {
		t.Fatal(err)
	}
}

func TestQuickTransactionProcessLoss(t *testing.T) {
	if directory := os.Getenv("BRERA_QUICK_LOCK_TEST_DIRECTORY"); directory != "" {
		release, ok, err := tryAcquireQuickFileLock(directory, quickTestKey+".transaction")
		if err != nil || !ok {
			t.Fatalf("child lock = %v, %v", ok, err)
		}
		defer release()
		fmt.Println("quick-lock-ready")
		time.Sleep(30 * time.Second)
		return
	}
	directory := t.TempDir()
	cmd := exec.Command(os.Args[0], "-test.run=^TestQuickTransactionProcessLoss$")
	cmd.Env = append(os.Environ(), "BRERA_QUICK_LOCK_TEST_DIRECTORY="+directory)
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	var stderr bytes.Buffer
	cmd.Stderr = &stderr
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	defer func() {
		if cmd.ProcessState == nil {
			_ = cmd.Process.Kill()
			_ = cmd.Wait()
		}
	}()
	ready := make(chan string, 1)
	go func() {
		scanner := bufio.NewScanner(stdout)
		if scanner.Scan() {
			ready <- scanner.Text()
		}
	}()
	select {
	case line := <-ready:
		if line != "quick-lock-ready" {
			t.Fatalf("unexpected child output %q: %s", line, stderr.String())
		}
	case <-time.After(5 * time.Second):
		t.Fatalf("child did not acquire lock: %s", stderr.String())
	}
	if release, ok, err := tryAcquireQuickFileLock(directory, quickTestKey+".transaction"); err != nil || ok {
		if ok {
			release()
		}
		t.Fatalf("live child lock = %v, %v", ok, err)
	}
	if err := cmd.Process.Kill(); err != nil {
		t.Fatal(err)
	}
	_ = cmd.Wait()
	release, ok, err := tryAcquireQuickFileLock(directory, quickTestKey+".transaction")
	if err != nil || !ok {
		t.Fatalf("lock after child exit = %v, %v", ok, err)
	}
	release()
}

func TestQuickManifestUpdatesMetadataWithoutRewritingPayload(t *testing.T) {
	directory := t.TempDir()
	store := &quickStore{directory: directory}
	payload := bytes.Repeat([]byte{0x7a}, 8<<20)
	orphanDigest := sha256.Sum256([]byte("interrupted"))
	orphan := store.quickPayloadPath(quickTestKey, hex.EncodeToString(orphanDigest[:]))
	if err := os.WriteFile(orphan, []byte("interrupted"), 0o600); err != nil {
		t.Fatal(err)
	}
	want := base64.StdEncoding.EncodeToString(payload)
	if err := store.write(quickTestKey, want, true); err != nil {
		t.Fatal(err)
	}
	journal := `{"version":1,"token":"new"}`
	if err := store.writeJournal(quickTestKey, journal); err != nil {
		t.Fatal(err)
	}
	manifest, err := os.ReadFile(filepath.Join(directory, quickTestKey+".brq"))
	if err != nil || !strings.HasPrefix(string(manifest), quickManifestMagic) || len(manifest) > 256 {
		t.Fatalf("manifest length = %d, %v", len(manifest), err)
	}
	digest := sha256.Sum256(payload)
	path := store.quickPayloadPath(quickTestKey, hex.EncodeToString(digest[:]))
	before, err := os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(orphan); !os.IsNotExist(err) {
		t.Fatalf("interrupted payload was not reclaimed: %v", err)
	}
	if ok, err := store.finalizeIfJournal(quickTestKey, journal); err != nil || !ok {
		t.Fatalf("finalize = %v, %v", ok, err)
	}
	after, err := os.Stat(path)
	if err != nil || !os.SameFile(before, after) || !before.ModTime().Equal(after.ModTime()) {
		t.Fatalf("metadata update rewrote payload: %v", err)
	}
	if got, err := store.read(quickTestKey); err != nil || got != want {
		t.Fatalf("payload = %v, %v", len(got), err)
	}
	if authoritative, err := store.authoritative(quickTestKey); err != nil || authoritative {
		t.Fatalf("final authority = %v, %v", authoritative, err)
	}
	if err := os.WriteFile(path, bytes.Repeat([]byte{0x7b}, len(payload)), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := store.read(quickTestKey); err == nil {
		t.Fatal("accepted a corrupted payload")
	}
}

func TestPlayerReloadRetiresQuickTransactions(t *testing.T) {
	directory := t.TempDir()
	player := quickTestBridge(directory, "", "nonce")
	player.playerMode = true
	player.now = time.Now
	if err := player.begin("1:first-page", "nonce"); err != nil {
		t.Fatal(err)
	}
	token := waitForQuickLock(t, player, "1:first-page", "nonce")
	started := make(chan struct{})
	release := make(chan struct{})
	finished := make(chan error, 1)
	go func() {
		finished <- player.withQuickSaveLock(quickTestKey, token, "1:first-page", "nonce", func() error {
			close(started)
			<-release
			return nil
		})
	}()
	<-started
	if err := player.begin("2:second-page", "nonce"); err != nil {
		t.Fatal(err)
	}
	if err := player.end("1:first-page", "nonce"); err != nil {
		t.Fatal(err)
	}
	if err := player.begin("1:delayed-page", "nonce"); err == nil {
		t.Fatal("accepted an older delayed page")
	}
	assertQuickLockBusy(t, player, "2:second-page", "nonce")
	close(release)
	if err := <-finished; err != nil {
		t.Fatal(err)
	}
	next := waitForQuickLock(t, player, "2:second-page", "nonce")
	if _, err := player.tryLockQuickSave(quickTestKey, "1:first-page", "nonce"); err == nil {
		t.Fatal("retired page acquired a Quick Save lock")
	}
	if err := player.unlockQuickSave(next, "2:second-page", "nonce"); err != nil {
		t.Fatal(err)
	}
}
