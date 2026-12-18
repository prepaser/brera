package desktop

import (
	"errors"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"testing"
)

func TestVerifiedDirectoryAliasesPersistAndRejectReplacement(t *testing.T) {
	root := t.TempDir()
	path := filepath.Join(root, "project")
	if err := os.Mkdir(path, 0700); err != nil {
		t.Fatal(err)
	}
	file, err := os.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	if directoryFingerprint(file) == "" {
		t.Skip("filesystem has no stable directory proof")
	}
	registry := filepath.Join(root, "config", "directories.json")
	firstID := "native-path:" + strings.Repeat("a", 64)
	secondID := "native-path:" + strings.Repeat("b", 64)
	first, aliases, _, err := newDirectoryRegistry(registry).verifiedAliases(firstID, path, file)
	if err != nil || first == "" || len(aliases) != 0 {
		t.Fatalf("first=%q aliases=%v err=%v", first, aliases, err)
	}
	second, aliases, _, err := newDirectoryRegistry(registry).verifiedAliases(secondID, path, file)
	if err != nil || second != first || !slices.Contains(aliases, firstID) {
		t.Fatalf("second=%q aliases=%v err=%v", second, aliases, err)
	}
	if err := os.Rename(path, path+"-old"); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(path, 0700); err != nil {
		t.Fatal(err)
	}
	replacement, err := os.Open(path)
	if err != nil {
		t.Fatal(err)
	}
	defer replacement.Close()
	other, aliases, _, err := newDirectoryRegistry(registry).verifiedAliases(firstID, path, replacement)
	if err != nil || other == "" || other == first || slices.Contains(aliases, secondID) {
		t.Fatalf("replacement=%q aliases=%v err=%v", other, aliases, err)
	}
	if err := os.Rename(path, path+"-new"); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(path+"-old", path); err != nil {
		t.Fatal(err)
	}
	got, aliases, _, err := newDirectoryRegistry(registry).verifiedAliases(secondID, path, file)
	if err != nil || got != first || !slices.Contains(aliases, firstID) {
		t.Fatalf("original=%q aliases=%v err=%v", got, aliases, err)
	}
}

func TestVerifiedDirectoryAliasesSerializeAcrossRegistries(t *testing.T) {
	root := t.TempDir()
	file, err := os.Open(root)
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	if directoryFingerprint(file) == "" {
		t.Skip("filesystem has no stable directory proof")
	}
	path := filepath.Join(t.TempDir(), "directories.json")
	registries := []*directoryRegistry{newDirectoryRegistry(path), newDirectoryRegistry(path)}
	var canonical [2]string
	var failures [2]error
	var wait sync.WaitGroup
	for index := range registries {
		wait.Go(func() {
			id := "native-path:" + strings.Repeat(string(rune('a'+index)), 64)
			canonical[index], _, _, failures[index] = registries[index].verifiedAliases(id, root, file)
		})
	}
	wait.Wait()
	if failures[0] != nil || failures[1] != nil || canonical[0] == "" || canonical[0] != canonical[1] {
		t.Fatalf("canonical=%v errors=%v", canonical, failures)
	}
}

func TestVerifiedDirectoryAliasesFailClosedOnRegistryError(t *testing.T) {
	root := t.TempDir()
	file, err := os.Open(root)
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	if directoryFingerprint(file) == "" {
		t.Skip("filesystem has no stable directory proof")
	}
	blocked := filepath.Join(t.TempDir(), "not-a-directory")
	if err := os.WriteFile(blocked, nil, 0600); err != nil {
		t.Fatal(err)
	}
	canonical, _, _, err := newDirectoryRegistry(filepath.Join(blocked, "directories.json")).verifiedAliases("native-path:"+strings.Repeat("a", 64), root, file)
	if err == nil || canonical != "" {
		t.Fatalf("canonical=%q err=%v", canonical, err)
	}
}

func TestVerifiedDirectoryAliasesRejectInvalidPathEncoding(t *testing.T) {
	root := t.TempDir()
	file, err := os.Open(root)
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	invalid := string([]byte{'/', 0xff})
	canonical, _, _, err := newDirectoryRegistry(filepath.Join(t.TempDir(), "directories.json")).verifiedAliases("native-path:"+strings.Repeat("a", 64), invalid, file)
	if !errors.Is(err, errDirectoryPathEncoding) || canonical != "" {
		t.Fatalf("canonical=%q err=%v", canonical, err)
	}
}

func TestVerifiedDirectoryAliasesFollowRenamedDirectory(t *testing.T) {
	root := t.TempDir()
	oldPath := filepath.Join(root, "old")
	newPath := filepath.Join(root, "new")
	if err := os.Mkdir(oldPath, 0o700); err != nil {
		t.Fatal(err)
	}
	oldFile, err := os.Open(oldPath)
	if err != nil {
		t.Fatal(err)
	}
	defer oldFile.Close()
	if directoryFingerprint(oldFile) == "" {
		t.Skip("filesystem has no stable directory proof")
	}
	registryPath := filepath.Join(root, "config", "directories.json")
	oldID := stableDirectoryIdentity(oldPath)
	canonical, _, _, err := newDirectoryRegistry(registryPath).verifiedAliases(oldID, oldPath, oldFile)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(oldPath, newPath); err != nil {
		t.Fatal(err)
	}
	newFile, err := os.Open(newPath)
	if err != nil {
		t.Fatal(err)
	}
	defer newFile.Close()
	newID := stableDirectoryIdentity(newPath)
	got, aliases, _, err := newDirectoryRegistry(registryPath).verifiedAliases(newID, newPath, newFile)
	if err != nil || got != canonical || !slices.Contains(aliases, oldID) {
		t.Fatalf("canonical=%q aliases=%v err=%v", got, aliases, err)
	}
	if err := os.Mkdir(oldPath, 0o700); err != nil {
		t.Fatal(err)
	}
	replacement, err := os.Open(oldPath)
	if err != nil {
		t.Fatal(err)
	}
	defer replacement.Close()
	other, otherAliases, ambiguous, err := newDirectoryRegistry(registryPath).verifiedAliases(oldID, oldPath, replacement)
	if err != nil || other == "" || other == canonical || slices.Contains(otherAliases, newID) || !slices.Contains(ambiguous, oldID) {
		t.Fatalf("replacement=%q aliases=%v ambiguous=%v err=%v", other, otherAliases, ambiguous, err)
	}
	got, aliases, ambiguous, err = newDirectoryRegistry(registryPath).verifiedAliases(newID, newPath, newFile)
	if err != nil || got != canonical || !slices.Contains(aliases, oldID) || slices.Contains(ambiguous, oldID) {
		t.Fatalf("original=%q aliases=%v ambiguous=%v err=%v", got, aliases, ambiguous, err)
	}
}

func TestVerifiedDirectoryAliasesFollowRenameAfterPathReuse(t *testing.T) {
	root := t.TempDir()
	oldPath := filepath.Join(root, "old")
	newPath := filepath.Join(root, "new")
	if err := os.Mkdir(oldPath, 0o700); err != nil {
		t.Fatal(err)
	}
	oldFile, err := os.Open(oldPath)
	if err != nil {
		t.Fatal(err)
	}
	defer oldFile.Close()
	if directoryFingerprint(oldFile) == "" {
		t.Skip("filesystem has no stable directory proof")
	}
	registryPath := filepath.Join(root, "config", "directories.json")
	oldID := stableDirectoryIdentity(oldPath)
	canonical, _, _, err := newDirectoryRegistry(registryPath).verifiedAliases(oldID, oldPath, oldFile)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(oldPath, newPath); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(oldPath, 0o700); err != nil {
		t.Fatal(err)
	}
	moved, err := os.Open(newPath)
	if err != nil {
		t.Fatal(err)
	}
	defer moved.Close()
	got, aliases, _, err := newDirectoryRegistry(registryPath).verifiedAliases(stableDirectoryIdentity(newPath), newPath, moved)
	if err != nil || got != canonical || !slices.Contains(aliases, oldID) {
		t.Fatalf("canonical=%q aliases=%v err=%v", got, aliases, err)
	}
	replacement, err := os.Open(oldPath)
	if err != nil {
		t.Fatal(err)
	}
	defer replacement.Close()
	player := playerDirectoryIdentity(oldPath, replacement.Stat, newDirectoryRegistry(registryPath))
	if player.Canonical == "" || player.Canonical == canonical || !slices.Contains(player.AmbiguousAliases, oldID) {
		t.Fatalf("replacement player = %#v", player)
	}
}
