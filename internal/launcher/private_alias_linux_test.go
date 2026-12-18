package launcher

import (
	"context"
	"net/http"
	"os"
	"path/filepath"
	"testing"
	"time"
)

func TestPrivateAliasWaitObservesCancellation(t *testing.T) {
	root := t.TempDir()
	name := filepath.Join(root, "public.ERB")
	if err := os.WriteFile(name, []byte("source"), 0o600); err != nil {
		t.Fatal(err)
	}
	info, err := os.Stat(name)
	if err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	check := &privateAliasCheck{done: make(chan struct{})}
	s.privateAliasMu.Lock()
	s.privateAliasPending = check
	s.privateAliasMu.Unlock()
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan error, 1)
	go func() {
		_, err := s.hasPrivateFileIdentity(ctx, info)
		done <- err
	}()
	cancel()
	select {
	case err := <-done:
		if err != context.Canceled {
			t.Fatalf("canceled verification: %v", err)
		}
	case <-time.After(time.Second):
		t.Fatal("verification did not cancel while another check was pending")
	}
	s.privateAliasMu.Lock()
	s.privateAliasPending = nil
	close(check.done)
	s.privateAliasMu.Unlock()
}

func TestPrivateAliasCacheDetectsRestoredDirectoryModTime(t *testing.T) {
	root := t.TempDir()
	public := filepath.Join(root, "public.ERB")
	if err := os.WriteFile(public, []byte("source"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Link(public, filepath.Join(t.TempDir(), "backup")); err != nil {
		t.Skipf("hard links unavailable: %v", err)
	}
	s := startTestServer(t, root, Config{})
	status(t, do(t, s, http.MethodGet, "public.ERB", nil, nil), http.StatusOK)
	if s.privateAliases == nil {
		t.Fatal("alias cache was not initialized")
	}
	dir, err := os.Stat(root)
	if err != nil {
		t.Fatal(err)
	}
	private := filepath.Join(root, ".brera-delete-private.tmp")
	if err := os.Link(public, private); err != nil {
		t.Fatal(err)
	}
	if err := os.Chtimes(root, time.Now(), dir.ModTime()); err != nil {
		t.Fatal(err)
	}
	status(t, do(t, s, http.MethodGet, "public.ERB", nil, nil), http.StatusForbidden)
}

func TestPrivateAliasWitnessInvalidatesOnDirectoryChange(t *testing.T) {
	root := t.TempDir()
	dir, err := os.Open(root)
	if err != nil {
		t.Fatal(err)
	}
	defer dir.Close()
	witness := newPrivateAliasWitness()
	if witness == nil {
		t.Skip("inotify or mount information unavailable")
	}
	defer witness.close()
	if !witness.add(dir) {
		t.Skip("directory watch unavailable")
	}
	if !witness.valid() {
		t.Fatal("new directory witness is invalid")
	}
	if err := os.WriteFile(filepath.Join(root, "new"), []byte("source"), 0o600); err != nil {
		t.Fatal(err)
	}
	if witness.valid() {
		t.Fatal("directory mutation did not invalidate witness")
	}
	if witness.valid() {
		t.Fatal("directory witness became valid again")
	}
}

func TestPrivateAliasWitnessDetectsMountChange(t *testing.T) {
	witness := newPrivateAliasWitness()
	if witness == nil {
		t.Skip("inotify or mount information unavailable")
	}
	defer witness.close()
	witness.mounts = append(witness.mounts, 'x')
	if witness.valid() {
		t.Fatal("mount topology mismatch did not invalidate witness")
	}
}
