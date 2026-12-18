package desktop

import (
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
)

const (
	settingsDirectory = "brera"
	settingsFile      = "settings.json"
	maxSettingsKey    = 256
	maxSettingsValue  = 32 << 20
	maxQuickJournal   = 1 << 20
)

type settingsStore struct {
	path      string
	mu        sync.Mutex
	nextEpoch uint64
	sequences map[string]settingsVersion
}

type settingsVersion struct {
	epoch    uint64
	sequence uint64
}

type quickStore struct {
	directory string
}

func newQuickStore() *quickStore {
	config, err := os.UserConfigDir()
	if err != nil || config == "" {
		return &quickStore{}
	}
	return &quickStore{directory: filepath.Join(config, settingsDirectory, "quick")}
}

func (s *quickStore) read(key string) (string, error) {
	if err := validateQuickKey(key); err != nil {
		return "", err
	}
	if s.directory == "" {
		return "", errors.New("desktop quick-save path is unavailable")
	}
	unlock, err := acquireQuickFileLock(s.directory, key)
	if err != nil {
		return "", err
	}
	defer unlock()
	record, err := s.readRecordLocked(key, true)
	if errors.Is(err, os.ErrNotExist) {
		return "", nil
	}
	if err != nil {
		return "", fmt.Errorf("read desktop quick save: %w", err)
	}
	if len(record.payload) == 0 {
		return "", nil
	}
	return base64.StdEncoding.EncodeToString(record.payload), nil
}

func (s *quickStore) write(key, encoded string, authoritative bool) error {
	if err := validateQuickKey(key); err != nil {
		return err
	}
	if len(encoded) > (((64<<20)+2)/3)*4 {
		return errors.New("invalid desktop quick save")
	}
	data, err := base64.StdEncoding.DecodeString(encoded)
	if err != nil || len(data) == 0 || len(data) > 64<<20 {
		return errors.New("invalid desktop quick save")
	}
	if s.directory == "" {
		return errors.New("desktop quick-save path is unavailable")
	}
	if err := os.MkdirAll(s.directory, 0o700); err != nil {
		return fmt.Errorf("create desktop quick-save directory: %w", err)
	}
	unlock, err := acquireQuickFileLock(s.directory, key)
	if err != nil {
		return err
	}
	defer unlock()
	if err := s.writeQuickRecordLocked(key, quickRecord{payload: data, authoritative: authoritative}); err != nil {
		return err
	}
	return nil
}

func (s *quickStore) authoritative(key string) (bool, error) {
	if err := validateQuickKey(key); err != nil {
		return false, err
	}
	if s.directory == "" {
		return false, errors.New("desktop quick-save path is unavailable")
	}
	unlock, err := acquireQuickFileLock(s.directory, key)
	if err != nil {
		return false, err
	}
	defer unlock()
	record, err := s.readRecordLocked(key, false)
	if errors.Is(err, os.ErrNotExist) {
		return false, nil
	}
	if err != nil {
		return false, fmt.Errorf("read desktop quick-save marker: %w", err)
	}
	return record.authoritative, nil
}

func (s *quickStore) clearAuthority(key string) error {
	if err := validateQuickKey(key); err != nil {
		return err
	}
	if s.directory == "" {
		return errors.New("desktop quick-save path is unavailable")
	}
	unlock, err := acquireQuickFileLock(s.directory, key)
	if err != nil {
		return err
	}
	defer unlock()
	record, err := s.readRecordLocked(key, false)
	if errors.Is(err, os.ErrNotExist) {
		return nil
	}
	if err != nil {
		return fmt.Errorf("read desktop quick save: %w", err)
	}
	record.authoritative = false
	record.journal = ""
	return s.writeQuickRecordLocked(key, record)
}

func (s *quickStore) finalizeIfJournal(key, expected string) (bool, error) {
	if err := validateQuickKey(key); err != nil {
		return false, err
	}
	if expected == "" || len(expected) > maxQuickJournal {
		return false, errors.New("invalid quick-save journal token")
	}
	if s.directory == "" {
		return false, errors.New("desktop quick-save path is unavailable")
	}
	unlock, err := acquireQuickFileLock(s.directory, key)
	if err != nil {
		return false, err
	}
	defer unlock()
	record, err := s.readRecordLocked(key, false)
	if errors.Is(err, os.ErrNotExist) {
		return false, nil
	}
	if err != nil {
		return false, fmt.Errorf("read desktop quick save: %w", err)
	}
	if record.journal != expected {
		return false, nil
	}
	record.authoritative = false
	record.journal = ""
	if err := s.writeQuickRecordLocked(key, record); err != nil {
		return false, err
	}
	return true, nil
}

func (s *quickStore) discardIfJournal(key, expected string) (bool, error) {
	if err := validateQuickKey(key); err != nil {
		return false, err
	}
	if expected == "" || len(expected) > maxQuickJournal {
		return false, errors.New("invalid quick-save journal token")
	}
	if s.directory == "" {
		return false, errors.New("desktop quick-save path is unavailable")
	}
	unlock, err := acquireQuickFileLock(s.directory, key)
	if err != nil {
		return false, err
	}
	defer unlock()
	record, err := s.readRecordLocked(key, false)
	if errors.Is(err, os.ErrNotExist) {
		return false, nil
	}
	if err != nil {
		return false, fmt.Errorf("read desktop quick save: %w", err)
	}
	if record.journal != expected {
		return false, nil
	}
	record.journal = ""
	if err := s.writeQuickRecordLocked(key, record); err != nil {
		return false, err
	}
	return true, nil
}

func (s *quickStore) readJournal(key string) (string, error) {
	if err := validateQuickKey(key); err != nil {
		return "", err
	}
	if s.directory == "" {
		return "", errors.New("desktop quick-save path is unavailable")
	}
	unlock, err := acquireQuickFileLock(s.directory, key)
	if err != nil {
		return "", err
	}
	defer unlock()
	record, err := s.readRecordLocked(key, false)
	if errors.Is(err, os.ErrNotExist) {
		return "", nil
	}
	if err != nil {
		return "", fmt.Errorf("read desktop quick-save journal: %w", err)
	}
	return record.journal, nil
}

func (s *quickStore) writeJournal(key, value string) error {
	if err := validateQuickKey(key); err != nil {
		return err
	}
	if len(value) > maxQuickJournal || value != "" && !json.Valid([]byte(value)) {
		return errors.New("invalid desktop quick-save journal")
	}
	if s.directory == "" {
		return errors.New("desktop quick-save path is unavailable")
	}
	if err := os.MkdirAll(s.directory, 0o700); err != nil {
		return fmt.Errorf("create desktop quick-save directory: %w", err)
	}
	unlock, err := acquireQuickFileLock(s.directory, key)
	if err != nil {
		return err
	}
	defer unlock()
	record, err := s.readRecordLocked(key, false)
	if errors.Is(err, os.ErrNotExist) {
		if value == "" {
			return nil
		}
		record = quickRecord{}
	} else if err != nil {
		return fmt.Errorf("read desktop quick-save: %w", err)
	}
	record.journal = value
	return s.writeQuickRecordLocked(key, record)
}

type quickRecord struct {
	payload       []byte
	payloadID     string
	payloadLength uint32
	authoritative bool
	journal       string
}

func (s *quickStore) readRecordLocked(key string, loadPayload bool) (quickRecord, error) {
	return s.readQuickRecordLocked(key, loadPayload)
}

func validateQuickKey(key string) error {
	if len(key) != 64 {
		return errors.New("invalid desktop quick-save key")
	}
	for _, char := range key {
		if !((char >= '0' && char <= '9') || (char >= 'a' && char <= 'f')) {
			return errors.New("invalid desktop quick-save key")
		}
	}
	return nil
}

func atomicWrite(path string, data []byte, mode os.FileMode) error {
	dir := filepath.Dir(path)
	temp, err := os.CreateTemp(dir, ".brera-*.tmp")
	if err != nil {
		return fmt.Errorf("create temporary file: %w", err)
	}
	return commitAtomicWrite(temp, path, data, mode)
}

func commitAtomicWrite(temp *os.File, path string, data []byte, mode os.FileMode) error {
	dir := filepath.Dir(path)
	tempName := temp.Name()
	defer func() { _ = temp.Close(); _ = os.Remove(tempName) }()
	if err := temp.Chmod(mode); err != nil {
		return fmt.Errorf("protect temporary file: %w", err)
	}
	if _, err := temp.Write(data); err != nil {
		return fmt.Errorf("write temporary file: %w", err)
	}
	if err := temp.Sync(); err != nil {
		return fmt.Errorf("sync temporary file: %w", err)
	}
	if err := temp.Close(); err != nil {
		return fmt.Errorf("close temporary file: %w", err)
	}
	if err := os.Rename(tempName, path); err != nil {
		return fmt.Errorf("commit temporary file: %w", err)
	}
	if runtime.GOOS != "windows" {
		directory, err := os.Open(dir)
		if err != nil {
			return fmt.Errorf("open settings directory for sync: %w", err)
		}
		syncErr := directory.Sync()
		closeErr := directory.Close()
		if syncErr != nil {
			return fmt.Errorf("sync settings directory: %w", syncErr)
		}
		if closeErr != nil {
			return fmt.Errorf("close settings directory: %w", closeErr)
		}
	}
	return nil
}

func readLimited(path string, limit int64) ([]byte, error) {
	file, err := os.Open(path)
	if err != nil {
		return nil, err
	}
	defer file.Close()
	data, err := io.ReadAll(io.LimitReader(file, limit+1))
	if err != nil {
		return nil, err
	}
	if int64(len(data)) > limit {
		return nil, errors.New("file exceeds size limit")
	}
	return data, nil
}

func newSettingsStore() *settingsStore {
	config, err := os.UserConfigDir()
	if err != nil || config == "" {
		return &settingsStore{}
	}
	return &settingsStore{path: filepath.Join(config, settingsDirectory, settingsFile)}
}

func (s *settingsStore) entryPath(key string) string {
	return s.path + "." + s.entryKey(key)
}

func (s *settingsStore) read(key string) (string, error) {
	if err := validateSettingsKey(key); err != nil {
		return "", err
	}
	if s.path == "" {
		return "", errors.New("desktop settings path is unavailable")
	}
	unlock, err := s.lockEntryLocked(key)
	if err != nil {
		return "", err
	}
	defer unlock()
	data, err := readLimited(s.entryPath(key), maxSettingsValue)
	if errors.Is(err, os.ErrNotExist) {
		return "", nil
	}
	if err != nil {
		return "", fmt.Errorf("read desktop settings: %w", err)
	}
	if !json.Valid(data) {
		return "", errors.New("decode desktop settings: invalid JSON")
	}
	return string(data), nil
}

func (s *settingsStore) write(key, value string) error {
	return s.writeWithSequence(key, value, 0, 0)
}

func (s *settingsStore) beginWriter() uint64 {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.nextEpoch++
	return s.nextEpoch
}

func (s *settingsStore) writeWithSequence(key, value string, epoch, sequence uint64) error {
	if err := validateSettingsKey(key); err != nil {
		return err
	}
	if len(value) > maxSettingsValue || !json.Valid([]byte(value)) {
		return errors.New("invalid desktop settings value")
	}
	if s.path == "" {
		return errors.New("desktop settings path is unavailable")
	}
	unlock, err := s.lockEntryLocked(key)
	if err != nil {
		return err
	}
	defer unlock()
	if epoch > 0 && sequence > 0 {
		s.mu.Lock()
		current := s.sequences[key]
		s.mu.Unlock()
		if epoch < current.epoch || epoch == current.epoch && sequence <= current.sequence {
			return nil
		}
	}
	if key == "runtime" {
		current, err := readLimited(s.entryPath(key), maxSettingsValue)
		if err != nil && !errors.Is(err, os.ErrNotExist) {
			return fmt.Errorf("read desktop settings: %w", err)
		}
		if !replaceRuntimeSettings([]byte(value), current) {
			s.rememberVersion(key, epoch, sequence)
			return nil
		}
	}
	if err := atomicWrite(s.entryPath(key), []byte(value), 0o600); err != nil {
		return err
	}
	s.rememberVersion(key, epoch, sequence)
	return nil
}

func (s *settingsStore) rememberVersion(key string, epoch, sequence uint64) {
	if epoch == 0 || sequence == 0 {
		return
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.sequences == nil {
		s.sequences = make(map[string]settingsVersion)
	}
	s.sequences[key] = settingsVersion{epoch: epoch, sequence: sequence}
}

func replaceRuntimeSettings(next, current []byte) bool {
	nextTime, nextValid := runtimeSavedAt(next)
	currentTime, currentValid := runtimeSavedAt(current)
	return !currentValid || nextValid && nextTime >= currentTime
}

func runtimeSavedAt(data []byte) (float64, bool) {
	var value map[string]any
	if json.Unmarshal(data, &value) != nil {
		return 0, false
	}
	number, ok := value["savedAt"].(float64)
	if !ok || math.IsNaN(number) || math.IsInf(number, 0) || number < 0 || number > 1<<53-1 || math.Trunc(number) != number {
		return 0, false
	}
	return number, true
}

func (s *settingsStore) compareAndWrite(key, expected, next string) (bool, error) {
	return s.compareAndWriteWithSequence(key, expected, next, 0, 0)
}

func (s *settingsStore) compareAndWriteWithSequence(key, expected, next string, epoch, sequence uint64) (bool, error) {
	if err := validateSettingsKey(key); err != nil {
		return false, err
	}
	if len(expected) > maxSettingsValue || expected != "" && !json.Valid([]byte(expected)) {
		return false, errors.New("invalid expected desktop settings value")
	}
	if len(next) > maxSettingsValue || !json.Valid([]byte(next)) {
		return false, errors.New("invalid desktop settings value")
	}
	if s.path == "" {
		return false, errors.New("desktop settings path is unavailable")
	}
	unlock, err := s.lockEntryLocked(key)
	if err != nil {
		return false, err
	}
	defer unlock()
	if epoch > 0 && sequence > 0 {
		s.mu.Lock()
		current := s.sequences[key]
		s.mu.Unlock()
		if epoch < current.epoch || epoch == current.epoch && sequence <= current.sequence {
			return false, nil
		}
	}
	data, err := readLimited(s.entryPath(key), maxSettingsValue)
	if errors.Is(err, os.ErrNotExist) {
		data = nil
	} else if err != nil {
		return false, fmt.Errorf("read desktop settings: %w", err)
	}
	if string(data) != expected {
		return false, nil
	}
	if err := atomicWrite(s.entryPath(key), []byte(next), 0o600); err != nil {
		return false, err
	}
	s.rememberVersion(key, epoch, sequence)
	return true, nil
}

func (s *settingsStore) lockEntryLocked(key string) (func(), error) {
	dir := filepath.Dir(s.path)
	if err := os.MkdirAll(dir, 0o700); err != nil {
		return nil, fmt.Errorf("create desktop settings directory: %w", err)
	}
	unlock, err := acquireQuickFileLock(dir, s.entryKey(key))
	if err != nil {
		return nil, fmt.Errorf("lock desktop settings: %w", err)
	}
	return unlock, nil
}

func (s *settingsStore) entryKey(key string) string {
	digest := sha256.Sum256([]byte(key))
	return hex.EncodeToString(digest[:])
}

func validateSettingsKey(key string) error {
	if key == "" || len(key) > maxSettingsKey || strings.IndexByte(key, 0) >= 0 {
		return errors.New("invalid desktop settings key")
	}
	return nil
}
