package desktop

import (
	"crypto/sha256"
	"encoding/base64"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"unicode"
	"unicode/utf8"
)

const (
	extensionArchiveLimit  = 128 << 20
	extensionArchiveMagic  = "BRERAX01"
	extensionArchiveSuffix = ".brx"
)

type extensionStore struct {
	directory string
}

func newExtensionStore() *extensionStore {
	config, err := os.UserConfigDir()
	if err != nil || config == "" {
		return &extensionStore{}
	}
	return &extensionStore{directory: filepath.Join(config, settingsDirectory, "extensions")}
}

func extensionKey(id string) (string, error) {
	if id == "" || len(id) > extensionArchiveLimit || !utf8.ValidString(id) || strings.TrimSpace(id) != id || id == "." || id == ".." || strings.ContainsAny(id, `/\`) {
		return "", errors.New("invalid extension id")
	}
	for _, r := range id {
		if unicode.IsControl(r) {
			return "", errors.New("invalid extension id")
		}
	}
	sum := sha256.Sum256([]byte(id))
	return hex.EncodeToString(sum[:]), nil
}

func (s *extensionStore) path(id string) (string, string, error) {
	if s.directory == "" {
		return "", "", errors.New("desktop extension library is unavailable")
	}
	key, err := extensionKey(id)
	if err != nil {
		return "", "", err
	}
	return filepath.Join(s.directory, key+extensionArchiveSuffix), key, nil
}

func readExtensionID(file *os.File, key string) (string, error) {
	var header [len(extensionArchiveMagic) + 4]byte
	if _, err := io.ReadFull(file, header[:]); err != nil {
		return "", fmt.Errorf("read extension header: %w", err)
	}
	if string(header[:len(extensionArchiveMagic)]) != extensionArchiveMagic {
		return "", errors.New("invalid extension archive header")
	}
	size := binary.LittleEndian.Uint32(header[len(extensionArchiveMagic):])
	if size == 0 || size > extensionArchiveLimit {
		return "", errors.New("invalid extension id size")
	}
	info, err := file.Stat()
	if err != nil {
		return "", err
	}
	archiveSize := info.Size() - int64(len(header)) - int64(size)
	if archiveSize <= 0 || archiveSize > extensionArchiveLimit {
		return "", errors.New("invalid extension archive size")
	}
	id := make([]byte, size)
	if _, err := io.ReadFull(file, id); err != nil {
		return "", fmt.Errorf("read extension id: %w", err)
	}
	name := string(id)
	got, err := extensionKey(name)
	if err != nil || got != key {
		return "", errors.New("extension id does not match its file")
	}
	return name, nil
}

func openExtension(path string) (*os.File, error) {
	info, err := os.Lstat(path)
	if err != nil {
		return nil, err
	}
	if !info.Mode().IsRegular() {
		return nil, errors.New("extension archive is not a regular file")
	}
	return os.Open(path)
}

type extensionEntry struct {
	Key   string `json:"key"`
	ID    string `json:"id,omitempty"`
	Error string `json:"error,omitempty"`
}

func (s *extensionStore) list() ([]extensionEntry, error) {
	if s.directory == "" {
		return nil, errors.New("desktop extension library is unavailable")
	}
	entries, err := os.ReadDir(s.directory)
	if errors.Is(err, os.ErrNotExist) {
		return []extensionEntry{}, nil
	}
	if err != nil {
		return nil, fmt.Errorf("list extensions: %w", err)
	}
	catalog := make([]extensionEntry, 0, len(entries))
	for _, entry := range entries {
		name := entry.Name()
		if !strings.HasSuffix(name, extensionArchiveSuffix) {
			continue
		}
		key := strings.TrimSuffix(name, extensionArchiveSuffix)
		if validateQuickKey(key) != nil {
			continue
		}
		file, err := openExtension(filepath.Join(s.directory, name))
		if errors.Is(err, os.ErrNotExist) {
			continue
		}
		if err != nil {
			catalog = append(catalog, extensionEntry{Key: key, Error: "Cannot open extension archive"})
			continue
		}
		id, readErr := readExtensionID(file, key)
		closeErr := file.Close()
		if closeErr != nil {
			return nil, closeErr
		}
		if readErr != nil {
			catalog = append(catalog, extensionEntry{Key: key, Error: readErr.Error()})
			continue
		}
		catalog = append(catalog, extensionEntry{Key: key, ID: id})
	}
	return catalog, nil
}

func (s *extensionStore) read(id string) (string, error) {
	path, key, err := s.path(id)
	if err != nil {
		return "", err
	}
	file, err := openExtension(path)
	if err != nil {
		return "", fmt.Errorf("open extension: %w", err)
	}
	defer file.Close()
	if _, err := readExtensionID(file, key); err != nil {
		return "", err
	}
	data, err := io.ReadAll(io.LimitReader(file, extensionArchiveLimit+1))
	if err != nil {
		return "", fmt.Errorf("read extension archive: %w", err)
	}
	if len(data) == 0 || len(data) > extensionArchiveLimit {
		return "", errors.New("extension archive exceeds size limit or is empty")
	}
	return base64.StdEncoding.EncodeToString(data), nil
}

func (s *extensionStore) install(id, encoded string) error {
	path, key, err := s.path(id)
	if err != nil {
		return err
	}
	if len(encoded) == 0 || len(encoded) > base64.StdEncoding.EncodedLen(extensionArchiveLimit) {
		return errors.New("extension archive exceeds size limit or is empty")
	}
	unlock, err := acquireQuickFileLock(s.directory, key)
	if err != nil {
		return err
	}
	defer unlock()
	if _, err := os.Lstat(path); err == nil {
		return errors.New("extension is already installed")
	} else if !errors.Is(err, os.ErrNotExist) {
		return err
	}
	temp, err := os.CreateTemp(s.directory, ".brera-extension-*.tmp")
	if err != nil {
		return fmt.Errorf("create extension temporary file: %w", err)
	}
	tempName := temp.Name()
	defer func() { _ = temp.Close(); _ = os.Remove(tempName) }()
	if err := temp.Chmod(0o600); err != nil {
		return err
	}
	var header [len(extensionArchiveMagic) + 4]byte
	copy(header[:], extensionArchiveMagic)
	binary.LittleEndian.PutUint32(header[len(extensionArchiveMagic):], uint32(len(id)))
	if _, err := temp.Write(header[:]); err != nil {
		return err
	}
	if _, err := io.WriteString(temp, id); err != nil {
		return err
	}
	reader := base64.NewDecoder(base64.StdEncoding.Strict(), strings.NewReader(encoded))
	n, err := io.Copy(temp, io.LimitReader(reader, extensionArchiveLimit+1))
	if err != nil {
		return fmt.Errorf("decode extension archive: %w", err)
	}
	if n == 0 || n > extensionArchiveLimit {
		return errors.New("extension archive exceeds size limit or is empty")
	}
	if err := temp.Sync(); err != nil {
		return err
	}
	if err := temp.Close(); err != nil {
		return err
	}
	if err := os.Rename(tempName, path); err != nil {
		return fmt.Errorf("install extension: %w", err)
	}
	return syncExtensionDirectory(s.directory)
}

func (s *extensionStore) remove(id string) error {
	path, key, err := s.path(id)
	if err != nil {
		return err
	}
	return s.removePath(path, key, false)
}

func (s *extensionStore) removeDamaged(key string) error {
	if s.directory == "" || validateQuickKey(key) != nil {
		return errors.New("invalid damaged extension key")
	}
	return s.removePath(filepath.Join(s.directory, key+extensionArchiveSuffix), key, true)
}

func (s *extensionStore) removePath(path, key string, damaged bool) error {
	unlock, err := acquireQuickFileLock(s.directory, key)
	if err != nil {
		return err
	}
	defer unlock()
	if damaged {
		file, err := openExtension(path)
		if errors.Is(err, os.ErrNotExist) {
			return nil
		}
		if err != nil {
			return err
		}
		_, readErr := readExtensionID(file, key)
		closeErr := file.Close()
		if closeErr != nil {
			return closeErr
		}
		if readErr == nil {
			return errors.New("extension is no longer damaged")
		}
	}
	if err := os.Remove(path); errors.Is(err, os.ErrNotExist) {
		return nil
	} else if err != nil {
		return fmt.Errorf("remove extension: %w", err)
	}
	return syncExtensionDirectory(s.directory)
}

func syncExtensionDirectory(path string) error {
	if runtime.GOOS == "windows" {
		return nil
	}
	directory, err := os.Open(path)
	if err != nil {
		return err
	}
	defer directory.Close()
	return directory.Sync()
}
