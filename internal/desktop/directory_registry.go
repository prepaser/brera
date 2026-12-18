package desktop

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"sync"
	"unicode/utf8"
)

const (
	directoryRegistryFile        = "directories.json"
	maxDirectoryRegistryEntries  = 64
	maxDirectoryRegistryBytes    = 128 << 10
	maxDirectoryRegistryIdentity = 128
	maxDirectoryRegistryPath     = 32 << 10
)

type directoryRegistryEntry struct {
	Identity string `json:"identity"`
	Path     string `json:"path"`
}

type directoryRegistryData struct {
	Version int                      `json:"version"`
	Entries []directoryRegistryEntry `json:"entries"`
}

type directoryRegistry struct {
	path    string
	mu      sync.Mutex
	entries []directoryRegistryEntry
	pending []directoryRegistryEntry
}

var errDirectoryPathEncoding = errors.New("directory path is not valid UTF-8")

func newDirectoryRegistry(path string) *directoryRegistry {
	r := &directoryRegistry{path: path}
	if path == "" {
		return r
	}
	r.entries, _ = readDirectoryRegistry(path)
	return r
}

func defaultDirectoryRegistry() *directoryRegistry {
	config, err := os.UserConfigDir()
	if err != nil || config == "" {
		return newDirectoryRegistry("")
	}
	return newDirectoryRegistry(filepath.Join(config, settingsDirectory, directoryRegistryFile))
}

func validDirectoryRegistryEntry(entry directoryRegistryEntry) bool {
	return len(entry.Identity) > len("native-path:") &&
		len(entry.Identity) <= maxDirectoryRegistryIdentity &&
		len(entry.Path) > 0 && len(entry.Path) <= maxDirectoryRegistryPath &&
		filepath.IsAbs(entry.Path) &&
		stableDirectoryIdentity(entry.Path) == entry.Identity
}

func (r *directoryRegistry) remember(identity, path string) error {
	if !utf8.ValidString(path) {
		return errDirectoryPathEncoding
	}
	entry := directoryRegistryEntry{Identity: identity, Path: path}
	if !validDirectoryRegistryEntry(entry) {
		return errors.New("invalid remembered directory")
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	r.refreshLocked()
	r.entries = rememberDirectoryEntry(r.entries, entry)
	return r.persistLocked(directoryRegistryOperation{kind: directoryRegistryRemember, entry: entry})
}

func (r *directoryRegistry) resolve(identity string) (string, bool) {
	if len(identity) == 0 || len(identity) > maxDirectoryRegistryIdentity {
		return "", false
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	r.refreshLocked()
	for _, entry := range r.entries {
		if entry.Identity == identity {
			return entry.Path, true
		}
	}
	return "", false
}

func (r *directoryRegistry) prepareForRestart(identities []string, handoff map[string]string) ([]directoryRegistryEntry, error) {
	if len(identities) == 0 {
		return nil, nil
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	durable, err := readDirectoryRegistry(r.path)
	if err != nil {
		return nil, fmt.Errorf("read directory history before restart: %w", err)
	}
	selected := make([]directoryRegistryEntry, 0, len(identities))
	for _, identity := range identities {
		var found directoryRegistryEntry
		for _, entries := range [][]directoryRegistryEntry{r.pending, r.entries, durable} {
			for _, entry := range entries {
				if entry.Identity == identity {
					found = entry
					break
				}
			}
			if found.Identity != "" {
				break
			}
		}
		if found.Identity == "" {
			found = directoryRegistryEntry{Identity: identity, Path: handoff[identity]}
		}
		if found.Identity == "" || !validReopenDirectory(identity, found.Path) {
			return nil, errors.New("remembered directory is unavailable")
		}
		duplicate := false
		for _, entry := range selected {
			duplicate = duplicate || entry.Identity == identity
		}
		if !duplicate {
			selected = append(selected, found)
		}
	}
	allDurable := true
	for _, entry := range selected {
		found := false
		for _, existing := range durable {
			found = found || existing == entry
		}
		allDurable = allDurable && found
	}
	if allDurable {
		return selected, nil
	}
	if err := r.persistLocked(directoryRegistryOperation{kind: directoryRegistryRestart, required: selected}); err != nil {
		return nil, fmt.Errorf("save directory history before restart: %w", err)
	}
	return selected, nil
}

func (r *directoryRegistry) promote(identity string) error {
	r.mu.Lock()
	defer r.mu.Unlock()
	var selected directoryRegistryEntry
	for _, entry := range r.entries {
		if entry.Identity == identity {
			selected = entry
			break
		}
	}
	r.refreshLocked()
	entries, ok := promoteDirectoryEntry(r.entries, identity)
	if !ok {
		if selected.Identity == "" {
			return errors.New("remembered directory is unavailable")
		}
		r.entries = rememberDirectoryEntry(r.entries, selected)
		return r.persistLocked(directoryRegistryOperation{kind: directoryRegistryPromote, identity: identity, entry: selected})
	}
	r.entries = entries
	return r.persistLocked(directoryRegistryOperation{kind: directoryRegistryPromote, identity: identity, entry: entries[0]})
}

const (
	directoryRegistryRemember = iota + 1
	directoryRegistryPromote
	directoryRegistryRestart
)

const directoryRegistryLockKey = "directory-registry"

type directoryRegistryOperation struct {
	kind     int
	identity string
	entry    directoryRegistryEntry
	required []directoryRegistryEntry
}

func readDirectoryRegistry(path string) ([]directoryRegistryEntry, error) {
	data, err := readLimited(path, maxDirectoryRegistryBytes)
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return nil, nil
		}
		return nil, err
	}
	var stored directoryRegistryData
	if err := json.Unmarshal(data, &stored); err != nil || stored.Version != 1 {
		if err == nil {
			err = errors.New("unsupported directory registry version")
		}
		return nil, err
	}
	entries := make([]directoryRegistryEntry, 0, min(len(stored.Entries), maxDirectoryRegistryEntries))
	for _, entry := range stored.Entries {
		if validDirectoryRegistryEntry(entry) {
			entries = append(entries, entry)
		}
		if len(entries) == maxDirectoryRegistryEntries {
			break
		}
	}
	return entries, nil
}

func rememberDirectoryEntry(entries []directoryRegistryEntry, entry directoryRegistryEntry) []directoryRegistryEntry {
	next := make([]directoryRegistryEntry, 0, maxDirectoryRegistryEntries)
	next = append(next, entry)
	for _, existing := range entries {
		if existing.Identity != entry.Identity {
			next = append(next, existing)
		}
		if len(next) == maxDirectoryRegistryEntries {
			break
		}
	}
	return next
}

func promoteDirectoryEntry(entries []directoryRegistryEntry, identity string) ([]directoryRegistryEntry, bool) {
	for index, entry := range entries {
		if entry.Identity != identity {
			continue
		}
		if index == 0 {
			return append([]directoryRegistryEntry(nil), entries...), true
		}
		next := make([]directoryRegistryEntry, 0, len(entries))
		next = append(next, entry)
		next = append(next, entries[:index]...)
		next = append(next, entries[index+1:]...)
		return next, true
	}
	return nil, false
}

func mergeDirectoryEntries(base, overlay []directoryRegistryEntry) []directoryRegistryEntry {
	next := make([]directoryRegistryEntry, 0, maxDirectoryRegistryEntries)
	seen := make(map[string]struct{}, maxDirectoryRegistryEntries)
	for _, entries := range [][]directoryRegistryEntry{overlay, base} {
		for _, entry := range entries {
			if _, ok := seen[entry.Identity]; ok {
				continue
			}
			seen[entry.Identity] = struct{}{}
			next = append(next, entry)
			if len(next) == maxDirectoryRegistryEntries {
				return next
			}
		}
	}
	return next
}

func (r *directoryRegistry) refreshLocked() {
	if r.path == "" {
		return
	}
	dir := filepath.Dir(r.path)
	unlock, err := acquireQuickFileLock(dir, directoryRegistryLockKey)
	if err != nil {
		return
	}
	defer unlock()
	entries, err := readDirectoryRegistry(r.path)
	if err != nil {
		return
	}
	if len(r.pending) != 0 {
		entries = mergeDirectoryEntries(entries, r.pending)
	}
	r.entries = entries
}

func (r *directoryRegistry) rememberPendingLocked(operation directoryRegistryOperation) {
	var entry directoryRegistryEntry
	switch operation.kind {
	case directoryRegistryRemember:
		entry = operation.entry
	case directoryRegistryPromote:
		entry = operation.entry
		if entry.Identity == "" {
			for _, candidate := range r.entries {
				if candidate.Identity == operation.identity {
					entry = candidate
					break
				}
			}
		}
	}
	if entry.Identity != "" {
		r.pending = rememberDirectoryEntry(r.pending, entry)
	}
}

func (r *directoryRegistry) persistLocked(operation directoryRegistryOperation) error {
	if r.path == "" {
		r.rememberPendingLocked(operation)
		return errors.New("directory registry path is unavailable")
	}
	dir := filepath.Dir(r.path)
	if err := os.MkdirAll(dir, 0o700); err != nil {
		r.rememberPendingLocked(operation)
		return fmt.Errorf("create directory registry directory: %w", err)
	}
	unlock, err := acquireQuickFileLock(dir, directoryRegistryLockKey)
	if err != nil {
		r.rememberPendingLocked(operation)
		return err
	}
	defer unlock()
	entries, err := readDirectoryRegistry(r.path)
	if err != nil {
		r.rememberPendingLocked(operation)
		return fmt.Errorf("read directory registry: %w", err)
	}
	entries = mergeDirectoryEntries(entries, r.pending)
	switch operation.kind {
	case directoryRegistryRemember:
		entries = rememberDirectoryEntry(entries, operation.entry)
	case directoryRegistryPromote:
		var ok bool
		entries, ok = promoteDirectoryEntry(entries, operation.identity)
		if !ok {
			if operation.entry.Identity == "" {
				r.rememberPendingLocked(operation)
				return errors.New("remembered directory is unavailable")
			}
			entries = rememberDirectoryEntry(entries, operation.entry)
		}
	case directoryRegistryRestart:
		for _, v := range slices.Backward(operation.required) {
			entries = rememberDirectoryEntry(entries, v)
		}
	default:
		r.rememberPendingLocked(operation)
		return errors.New("invalid directory registry operation")
	}
	for {
		data, err := json.Marshal(directoryRegistryData{Version: 1, Entries: entries})
		if err != nil {
			r.rememberPendingLocked(operation)
			return fmt.Errorf("encode directory registry: %w", err)
		}
		if len(data) <= maxDirectoryRegistryBytes {
			if err := atomicWrite(r.path, data, 0o600); err != nil {
				r.rememberPendingLocked(operation)
				return err
			}
			r.entries = entries
			r.pending = nil
			return nil
		}
		if len(entries) <= len(operation.required) {
			r.rememberPendingLocked(operation)
			return errors.New("directory registry entry exceeds size limit")
		}
		entries = entries[:len(entries)-1]
	}
}

func canonicalDirectoryPath(path string) (string, error) {
	if path == "" || len(path) > maxDirectoryRegistryPath {
		return "", errors.New("invalid selected directory")
	}
	abs, err := filepath.Abs(path)
	if err != nil {
		return "", fmt.Errorf("resolve selected directory: %w", err)
	}
	abs = filepath.Clean(abs)
	if resolved, err := filepath.EvalSymlinks(abs); err == nil {
		abs = filepath.Clean(resolved)
	}
	if !filepath.IsAbs(abs) || len(abs) > maxDirectoryRegistryPath {
		return "", errors.New("invalid selected directory")
	}
	return abs, nil
}

func validReopenDirectory(identity, path string) bool {
	info, err := os.Stat(path)
	return err == nil && info.IsDir() && stableDirectoryIdentity(path) == identity
}
