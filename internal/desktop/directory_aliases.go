package desktop

import (
	"encoding/hex"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"unicode/utf8"
)

const (
	directoryAliasesFile     = "directory-aliases.json"
	directoryAliasesLock     = "directory-aliases"
	maxDirectoryAliasesBytes = 8 << 20
)

type directoryAliasEntry struct {
	Identity  string `json:"identity"`
	Path      string `json:"path"`
	Proof     string `json:"proof"`
	Canonical string `json:"canonical"`
}

type directoryAliasData struct {
	Version int                   `json:"version"`
	Entries []directoryAliasEntry `json:"entries"`
}

func validAliasID(value, prefix string) bool {
	if !strings.HasPrefix(value, prefix) || len(value) != len(prefix)+64 {
		return false
	}
	_, err := hex.DecodeString(strings.TrimPrefix(value, prefix))
	return err == nil
}

func (r *directoryRegistry) verifiedAliases(identity, path string, selected *os.File) (string, []string, []string, error) {
	if !utf8.ValidString(path) {
		return "", nil, nil, errDirectoryPathEncoding
	}
	proof := directoryFingerprint(selected)
	if proof == "" || r.path == "" {
		return "", nil, nil, nil
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	dir := filepath.Dir(r.path)
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return "", nil, nil, err
	}
	unlock, err := acquireQuickFileLock(dir, directoryAliasesLock)
	if err != nil {
		return "", nil, nil, err
	}
	defer unlock()
	name := filepath.Join(dir, directoryAliasesFile)
	stored := directoryAliasData{Version: 1}
	data, err := readLimited(name, maxDirectoryAliasesBytes)
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		return "", nil, nil, err
	}
	if err == nil {
		if err := json.Unmarshal(data, &stored); err != nil || stored.Version != 1 {
			return "", nil, nil, errors.New("invalid directory alias registry")
		}
	}
	var canonical string
	var aliases []string
	owners := make(map[string]string, len(stored.Entries))
	for _, entry := range stored.Entries {
		if !validAliasID(entry.Identity, "native-path:") || !validAliasID(entry.Proof, "") || !validAliasID(entry.Canonical, "native-physical:") || !filepath.IsAbs(entry.Path) {
			return "", nil, nil, errors.New("invalid directory alias registry")
		}
		if _, ok := owners[entry.Identity]; !ok {
			owners[entry.Identity] = entry.Proof
		}
	}
	found := false
	for _, entry := range stored.Entries {
		if entry.Proof != proof {
			continue
		}
		file, err := os.Open(entry.Path)
		matches := errors.Is(err, os.ErrNotExist)
		if err == nil {
			matches = sameSelectedDirectory(selected, file) && directoryFingerprint(file) == entry.Proof ||
				sameDirectoryFilesystem(selected, file) && directoryFingerprint(file) != entry.Proof
			_ = file.Close()
		}
		if !matches {
			continue
		}
		if canonical == "" || entry.Canonical < canonical {
			canonical = entry.Canonical
		}
		if entry.Identity != identity && !slices.Contains(aliases, entry.Identity) {
			aliases = append(aliases, entry.Identity)
		}
		if !slices.Contains(aliases, entry.Canonical) {
			aliases = append(aliases, entry.Canonical)
		}
		found = found || entry.Identity == identity && entry.Path == path
	}
	if canonical == "" {
		id, err := randomID()
		if err != nil {
			return "", nil, nil, err
		}
		canonical = "native-physical:" + id
	}
	if !found {
		stored.Entries = append(stored.Entries, directoryAliasEntry{Identity: identity, Path: path, Proof: proof, Canonical: canonical})
		data, err := json.Marshal(stored)
		if err != nil {
			return "", nil, nil, err
		}
		if len(data) > maxDirectoryAliasesBytes {
			return "", nil, nil, errors.New("directory alias registry is full")
		}
		if err := atomicWrite(name, data, 0o600); err != nil {
			return "", nil, nil, err
		}
	}
	aliases = slices.DeleteFunc(aliases, func(alias string) bool { return alias == canonical })
	var ambiguous []string
	for _, alias := range append([]string{identity}, aliases...) {
		if owner, exists := owners[alias]; exists && owner != proof && !slices.Contains(ambiguous, alias) {
			ambiguous = append(ambiguous, alias)
		}
	}
	return canonical, aliases, ambiguous, nil
}
