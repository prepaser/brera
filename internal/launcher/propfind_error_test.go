package launcher

import (
	"context"
	"errors"
	"io"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestPropfindFailsWhenPublicSourceIsUnreadable(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "MAIN.ERB"), []byte("@SYSTEM_TITLE\nRETURN\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	locked := filepath.Join(root, "LOCKED.ERB")
	if err := os.WriteFile(locked, []byte("@OTHER\nRETURN\n"), 0o000); err != nil {
		t.Fatal(err)
	}
	if file, err := os.Open(locked); err == nil {
		file.Close()
		t.Skip("current user bypasses file permissions")
	} else if !errors.Is(err, os.ErrPermission) {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	response := do(t, s, methodPropfind, "", nil, map[string]string{"Depth": "1"})
	body, err := io.ReadAll(response.Body)
	response.Body.Close()
	if err != nil {
		t.Fatal(err)
	}
	if response.StatusCode != http.StatusForbidden || strings.Contains(string(body), "LOCKED.ERB") {
		t.Fatalf("unreadable source listing = %d %q", response.StatusCode, body)
	}
	if err := os.Chmod(locked, 0o600); err != nil {
		t.Fatal(err)
	}
	listing := status(t, do(t, s, methodPropfind, "", nil, map[string]string{"Depth": "1"}), http.StatusMultiStatus)
	if !strings.Contains(listing, "MAIN.ERB") || !strings.Contains(listing, "LOCKED.ERB") {
		t.Fatalf("readable source missing from listing: %s", listing)
	}
}

func TestPropfindAliasSnapshotRejectsChangedDirectory(t *testing.T) {
	root := t.TempDir()
	original := filepath.Join(root, "original.ERB")
	alias := filepath.Join(root, "alias.ERB")
	if err := os.WriteFile(original, []byte("source"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Link(original, alias); err != nil {
		t.Skipf("hard links unavailable: %v", err)
	}
	old := time.Unix(1_000_000_000, 0)
	if err := os.Chtimes(root, old, old); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	info, err := os.Stat(alias)
	if err != nil {
		t.Fatal(err)
	}
	aliases := &privateAliasListing{server: s}
	if private, err := s.privateFileIdentity(context.Background(), info, aliases); err != nil || private {
		t.Fatalf("initial identity = %t, %v", private, err)
	}
	if err := os.Rename(original, filepath.Join(root, ".brera-delete-private.tmp")); err != nil {
		t.Fatal(err)
	}
	if err := aliases.validate(context.Background()); !errors.Is(err, errPrivateAliasVerification) {
		t.Fatalf("changed directory = %v", err)
	}
	body := status(t, do(t, s, methodPropfind, "", nil, map[string]string{"Depth": "1"}), http.StatusMultiStatus)
	if strings.Contains(body, "alias.ERB") {
		t.Fatalf("private alias leaked into listing: %s", body)
	}
}

func TestPropfindAliasSnapshotReusesServerCache(t *testing.T) {
	root := t.TempDir()
	name := filepath.Join(root, "public.ERB")
	if err := os.WriteFile(name, []byte("source"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Link(name, filepath.Join(t.TempDir(), "backup")); err != nil {
		t.Skipf("hard links unavailable: %v", err)
	}
	s := startTestServer(t, root, Config{})
	info, err := os.Stat(name)
	if err != nil {
		t.Fatal(err)
	}
	first := &privateAliasListing{server: s}
	if private, err := s.privateFileIdentity(context.Background(), info, first); err != nil || private {
		t.Fatalf("first identity = %t, %v", private, err)
	}
	if first.shared == nil {
		t.Skip("server alias cache is unavailable on this filesystem")
	}
	second := &privateAliasListing{server: s}
	if private, err := s.privateFileIdentity(context.Background(), info, second); err != nil || private {
		t.Fatalf("second identity = %t, %v", private, err)
	}
	if first.shared != second.shared {
		t.Fatal("unchanged listing did not reuse the verified server snapshot")
	}
	if err := first.validate(context.Background()); err != nil {
		t.Fatalf("unchanged listing was rejected: %v", err)
	}
}

func TestPropfindDisappearingFileIsNotAnEmptyListing(t *testing.T) {
	root := t.TempDir()
	s := startTestServer(t, root, Config{})
	_, visible, err := s.propfindChildWithAliases(context.Background(), "gone.ERB", nil)
	if visible || !errors.Is(err, errReadDirectory) {
		t.Fatalf("missing public entry = visible %t, error %v", visible, err)
	}
	link := filepath.Join(root, "dangling.ERB")
	if err := os.Symlink("gone.ERB", link); err != nil {
		t.Skipf(symlinkUnavailableFmt, err)
	}
	_, visible, err = s.propfindChildWithAliases(context.Background(), "dangling.ERB", nil)
	if visible || err != nil {
		t.Fatalf("dangling symlink = visible %t, error %v", visible, err)
	}
}

func TestPropfindSkipsEscapingSymlink(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "MAIN.ERB"), []byte("@SYSTEM_TITLE\nRETURN\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	outside := filepath.Join(t.TempDir(), "outside.ERB")
	if err := os.WriteFile(outside, []byte("@HIDDEN\nRETURN\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, filepath.Join(root, "outside-link.ERB")); err != nil {
		t.Skipf(symlinkUnavailableFmt, err)
	}
	s := startTestServer(t, root, Config{})
	listing := status(t, do(t, s, methodPropfind, "", nil, map[string]string{"Depth": "1"}), http.StatusMultiStatus)
	if !strings.Contains(listing, "MAIN.ERB") || strings.Contains(listing, "outside-link.ERB") {
		t.Fatalf("unexpected source listing: %s", listing)
	}
}

func TestPropfindChildrenRejectsReplacedDirectory(t *testing.T) {
	root := t.TempDir()
	directory := filepath.Join(root, "game")
	if err := os.Mkdir(directory, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(directory, "old.ERB"), []byte("old"), 0o600); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	info, err := s.propfindInfo(context.Background(), "game")
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(directory, filepath.Join(root, "previous")); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(directory, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(directory, "new.ERB"), []byte("new"), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := s.propfindChildren(context.Background(), "game", info); !errors.Is(err, errSnapshotChanged) {
		t.Fatalf("listing after directory replacement = %v", err)
	}
}
