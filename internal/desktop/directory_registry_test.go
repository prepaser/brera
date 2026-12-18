package desktop

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func writeDirectoryRegistryFixture(t *testing.T, path string, entries []directoryRegistryEntry) {
	t.Helper()
	data, err := json.Marshal(directoryRegistryData{Version: 1, Entries: entries})
	if err != nil {
		t.Fatal(err)
	}
	if err := atomicWrite(path, data, 0o600); err != nil {
		t.Fatal(err)
	}
}

func directoryRegistryFixtureEntries(root, prefix string) []directoryRegistryEntry {
	entries := make([]directoryRegistryEntry, 0, maxDirectoryRegistryEntries)
	for index := maxDirectoryRegistryEntries - 1; index >= 0; index-- {
		path := filepath.Join(root, fmt.Sprintf("%s-%02d", prefix, index))
		entries = append(entries, directoryRegistryEntry{Identity: stableDirectoryIdentity(path), Path: path})
	}
	return entries
}

func TestDirectoryRegistryTrimsOldEntriesToPersistedSize(t *testing.T) {
	path := filepath.Join(t.TempDir(), "directories.json")
	registry := newDirectoryRegistry(path)
	var newest directoryRegistryEntry
	for index := 0; index < maxDirectoryRegistryEntries; index++ {
		root := filepath.Join("/tmp", fmt.Sprintf("brera-%02d-%s", index, strings.Repeat("x", 3700)))
		newest = directoryRegistryEntry{Identity: stableDirectoryIdentity(root), Path: root}
		if err := registry.remember(newest.Identity, newest.Path); err != nil {
			t.Fatal(err)
		}
	}
	info, err := os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}
	if info.Size() > maxDirectoryRegistryBytes {
		t.Fatalf("registry size = %d, limit = %d", info.Size(), maxDirectoryRegistryBytes)
	}
	reloaded := newDirectoryRegistry(path)
	if root, ok := reloaded.resolve(newest.Identity); !ok || root != newest.Path {
		t.Fatalf("newest entry was not persisted: %q, %v", root, ok)
	}
	if len(reloaded.entries) >= maxDirectoryRegistryEntries {
		t.Fatalf("registry was not trimmed: %d entries", len(reloaded.entries))
	}
}

func TestDirectoryRegistryPromotesRecentEntry(t *testing.T) {
	registry := newDirectoryRegistry(filepath.Join(t.TempDir(), "directories.json"))
	first := directoryRegistryEntry{Identity: stableDirectoryIdentity("/tmp/brera-first"), Path: "/tmp/brera-first"}
	second := directoryRegistryEntry{Identity: stableDirectoryIdentity("/tmp/brera-second"), Path: "/tmp/brera-second"}
	if err := registry.remember(first.Identity, first.Path); err != nil {
		t.Fatal(err)
	}
	if err := registry.remember(second.Identity, second.Path); err != nil {
		t.Fatal(err)
	}
	if err := registry.promote(first.Identity); err != nil {
		t.Fatal(err)
	}
	if len(registry.entries) < 2 || registry.entries[0].Identity != first.Identity {
		t.Fatalf("entries were not promoted: %#v", registry.entries)
	}
}

func TestDirectoryRegistryMergesIndependentInstances(t *testing.T) {
	path := filepath.Join(t.TempDir(), "directories.json")
	first := newDirectoryRegistry(path)
	second := newDirectoryRegistry(path)
	firstEntry := directoryRegistryEntry{Identity: stableDirectoryIdentity("/tmp/brera-first-instance"), Path: "/tmp/brera-first-instance"}
	secondEntry := directoryRegistryEntry{Identity: stableDirectoryIdentity("/tmp/brera-second-instance"), Path: "/tmp/brera-second-instance"}
	if err := first.remember(firstEntry.Identity, firstEntry.Path); err != nil {
		t.Fatal(err)
	}
	if err := second.remember(secondEntry.Identity, secondEntry.Path); err != nil {
		t.Fatal(err)
	}
	if got, ok := first.resolve(secondEntry.Identity); !ok || got != secondEntry.Path {
		t.Fatalf("stale instance did not refresh: %q, %v", got, ok)
	}
	reloaded := newDirectoryRegistry(path)
	if got, ok := reloaded.resolve(firstEntry.Identity); !ok || got != firstEntry.Path {
		t.Fatalf("first entry was lost: %q, %v", got, ok)
	}
	if got, ok := reloaded.resolve(secondEntry.Identity); !ok || got != secondEntry.Path {
		t.Fatalf("second entry was lost: %q, %v", got, ok)
	}
}

func TestDirectoryRegistryKeepsSessionEntryAfterPersistFailure(t *testing.T) {
	root := t.TempDir()
	failedPath := filepath.Join(root, "directories.json")
	if err := os.Mkdir(failedPath, 0o700); err != nil {
		t.Fatal(err)
	}
	sentinel := filepath.Join(failedPath, "keep")
	if err := os.WriteFile(sentinel, []byte("keep"), 0o600); err != nil {
		t.Fatal(err)
	}
	registry := newDirectoryRegistry(failedPath)
	entry := directoryRegistryEntry{Identity: stableDirectoryIdentity(filepath.Join(root, "game")), Path: filepath.Join(root, "game")}
	if err := registry.remember(entry.Identity, entry.Path); err == nil {
		t.Fatal("persist unexpectedly succeeded")
	}
	if got, ok := registry.resolve(entry.Identity); !ok || got != entry.Path {
		t.Fatalf("session entry was not retained: %q, %v", got, ok)
	}
	if got, err := os.ReadFile(sentinel); err != nil || string(got) != "keep" {
		t.Fatalf("failed persistence changed the registry directory: %q, %v", got, err)
	}

	persistedPath := filepath.Join(root, "persisted", "directories.json")
	registry.path = persistedPath
	second := directoryRegistryEntry{Identity: stableDirectoryIdentity(filepath.Join(root, "extension")), Path: filepath.Join(root, "extension")}
	if err := registry.remember(second.Identity, second.Path); err != nil {
		t.Fatal(err)
	}
	reloaded := newDirectoryRegistry(persistedPath)
	if _, ok := reloaded.resolve(entry.Identity); !ok {
		t.Fatal("pending session entry was not retried")
	}
	if _, ok := reloaded.resolve(second.Identity); !ok {
		t.Fatal("new entry was not persisted with pending session entry")
	}
}

func TestDirectoryRegistryFailedPendingEntryDoesNotResurrectEvictedHistory(t *testing.T) {
	root := t.TempDir()
	path := filepath.Join(root, "directories.json")
	writeDirectoryRegistryFixture(t, path, directoryRegistryFixtureEntries(root, "initial"))
	stale := newDirectoryRegistry(path)
	failedPath := filepath.Join(root, "failed-registry")
	if err := os.Mkdir(failedPath, 0o700); err != nil {
		t.Fatal(err)
	}
	stale.path = failedPath
	pendingPath := filepath.Join(root, "pending")
	if err := stale.remember(stableDirectoryIdentity(pendingPath), pendingPath); err == nil {
		t.Fatal("persist unexpectedly succeeded")
	}

	writeDirectoryRegistryFixture(t, path, directoryRegistryFixtureEntries(root, "replacement"))
	stale.path = path
	finalPath := filepath.Join(root, "final")
	if err := stale.remember(stableDirectoryIdentity(finalPath), finalPath); err != nil {
		t.Fatal(err)
	}

	reloaded := newDirectoryRegistry(path)
	if _, ok := reloaded.resolve(stableDirectoryIdentity(filepath.Join(root, "initial-00"))); ok {
		t.Fatal("failed session state resurrected evicted history")
	}
	for _, entryPath := range []string{pendingPath, finalPath, filepath.Join(root, "replacement-63")} {
		if _, ok := reloaded.resolve(stableDirectoryIdentity(entryPath)); !ok {
			t.Fatalf("entry %q was lost", entryPath)
		}
	}
}

func TestDirectoryRegistryPromoteReconcilesConcurrentMRUChanges(t *testing.T) {
	root := t.TempDir()
	path := filepath.Join(root, "directories.json")
	firstPath := filepath.Join(root, "first")
	secondPath := filepath.Join(root, "second")
	first := directoryRegistryEntry{Identity: stableDirectoryIdentity(firstPath), Path: firstPath}
	second := directoryRegistryEntry{Identity: stableDirectoryIdentity(secondPath), Path: secondPath}
	writeDirectoryRegistryFixture(t, path, []directoryRegistryEntry{second, first})
	stale := newDirectoryRegistry(path)
	current := newDirectoryRegistry(path)
	newFirstPath := filepath.Join(root, "new-first")
	if err := current.remember(stableDirectoryIdentity(newFirstPath), newFirstPath); err != nil {
		t.Fatal(err)
	}
	if err := stale.promote(first.Identity); err != nil {
		t.Fatal(err)
	}
	reloaded := newDirectoryRegistry(path)
	if len(reloaded.entries) == 0 || reloaded.entries[0].Identity != first.Identity {
		t.Fatalf("stale promotion lost the selected MRU entry: %#v", reloaded.entries)
	}

	evictionPath := filepath.Join(root, "eviction.json")
	writeDirectoryRegistryFixture(t, evictionPath, directoryRegistryFixtureEntries(root, "seed"))
	selectedPath := filepath.Join(root, "seed-00")
	stale = newDirectoryRegistry(evictionPath)
	writeDirectoryRegistryFixture(t, evictionPath, directoryRegistryFixtureEntries(root, "replacement"))
	if err := stale.promote(stableDirectoryIdentity(selectedPath)); err != nil {
		t.Fatal(err)
	}
	reloaded = newDirectoryRegistry(evictionPath)
	if len(reloaded.entries) == 0 || reloaded.entries[0].Path != selectedPath {
		t.Fatalf("selected entry evicted during promotion: %#v", reloaded.entries)
	}
}
