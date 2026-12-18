package desktop

import (
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
)

const (
	quickManifestMagic  = "BRQ1"
	quickManifestHeader = len(quickManifestMagic) + 1 + 4 + 4 + sha256.Size
	maxQuickPayload     = 64 << 20
)

func (s *quickStore) readQuickRecordLocked(key string, loadPayload bool) (quickRecord, error) {
	data, err := readLimited(filepath.Join(s.directory, key+".brq"), int64(quickManifestHeader+maxQuickJournal))
	if err != nil {
		return quickRecord{}, err
	}
	if len(data) < quickManifestHeader || string(data[:len(quickManifestMagic)]) != quickManifestMagic || data[4] > 1 {
		return quickRecord{}, errors.New("invalid desktop quick save")
	}
	journalLength := binary.BigEndian.Uint32(data[5:9])
	payloadLength := binary.BigEndian.Uint32(data[9:13])
	if journalLength > maxQuickJournal || payloadLength > maxQuickPayload || len(data) != quickManifestHeader+int(journalLength) {
		return quickRecord{}, errors.New("invalid desktop quick save")
	}
	var digest [sha256.Size]byte
	copy(digest[:], data[13:quickManifestHeader])
	record := quickRecord{authoritative: data[4] == 1, journal: string(data[quickManifestHeader:]), payloadLength: payloadLength}
	if payloadLength == 0 {
		if digest != ([sha256.Size]byte{}) {
			return quickRecord{}, errors.New("invalid desktop quick save")
		}
		return record, nil
	}
	record.payloadID = hex.EncodeToString(digest[:])
	path := s.quickPayloadPath(key, record.payloadID)
	info, err := os.Stat(path)
	if err != nil || !info.Mode().IsRegular() || info.Size() != int64(payloadLength) {
		return quickRecord{}, errors.New("desktop quick-save payload is unavailable")
	}
	if loadPayload {
		record.payload, err = readLimited(path, int64(payloadLength))
		if err != nil || len(record.payload) != int(payloadLength) || sha256.Sum256(record.payload) != digest {
			return quickRecord{}, errors.New("invalid desktop quick-save payload")
		}
	}
	return record, nil
}

func (s *quickStore) writeQuickRecordLocked(key string, record quickRecord) error {
	writtenPayload := len(record.payload) > 0
	if writtenPayload {
		digest := sha256.Sum256(record.payload)
		record.payloadID = hex.EncodeToString(digest[:])
		record.payloadLength = uint32(len(record.payload))
		staged := filepath.Join(s.directory, ".brera-quick-"+key+".tmp")
		if err := os.Remove(staged); err != nil && !errors.Is(err, os.ErrNotExist) {
			return fmt.Errorf("remove interrupted quick-save payload: %w", err)
		}
		temp, err := os.OpenFile(staged, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
		if err != nil {
			return fmt.Errorf("create temporary quick-save payload: %w", err)
		}
		if err := commitAtomicWrite(temp, s.quickPayloadPath(key, record.payloadID), record.payload, 0o600); err != nil {
			return fmt.Errorf("write desktop quick-save payload: %w", err)
		}
	}
	manifest := make([]byte, quickManifestHeader+len(record.journal))
	copy(manifest, quickManifestMagic)
	if record.authoritative {
		manifest[4] = 1
	}
	binary.BigEndian.PutUint32(manifest[5:9], uint32(len(record.journal)))
	binary.BigEndian.PutUint32(manifest[9:13], record.payloadLength)
	if record.payloadID != "" {
		digest, err := hex.DecodeString(record.payloadID)
		if err != nil || len(digest) != sha256.Size || record.payloadLength == 0 {
			return errors.New("invalid desktop quick-save payload identity")
		}
		copy(manifest[13:quickManifestHeader], digest)
	} else if record.payloadLength != 0 {
		return errors.New("invalid desktop quick-save payload identity")
	}
	copy(manifest[quickManifestHeader:], record.journal)
	if err := atomicWrite(filepath.Join(s.directory, key+".brq"), manifest, 0o600); err != nil {
		return err
	}
	if writtenPayload {
		s.pruneQuickPayloadsLocked(key, record.payloadID)
	}
	return nil
}

func (s *quickStore) quickPayloadPath(key, id string) string {
	return filepath.Join(s.directory, key+"."+id+".payload")
}

func (s *quickStore) pruneQuickPayloadsLocked(key, retained string) {
	entries, err := os.ReadDir(s.directory)
	if err != nil {
		return
	}
	for _, entry := range entries {
		name := entry.Name()
		if entry.IsDir() || !strings.HasPrefix(name, key+".") || !strings.HasSuffix(name, ".payload") {
			continue
		}
		id := strings.TrimSuffix(strings.TrimPrefix(name, key+"."), ".payload")
		if len(id) != sha256.Size*2 || id == retained {
			continue
		}
		if _, err := hex.DecodeString(id); err == nil {
			_ = os.Remove(filepath.Join(s.directory, name))
		}
	}
}
