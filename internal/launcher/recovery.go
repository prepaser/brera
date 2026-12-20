package launcher

import (
	"context"
	"encoding/base64"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"net/http"
	"os"
	"path"
	"strings"
	"time"
	"unicode"

	"crypto/rand"
	"encoding/hex"
)

func (s *Server) deleteTempName(rel string) (string, error) {
	b := make([]byte, 16)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	parent := path.Dir(rel)
	name := ".brera-delete-" + hex.EncodeToString(b) + ".tmp"
	if parent == "." {
		return name, nil
	}
	return parent + "/" + name, nil
}

func (s *Server) backupName(rel string) (string, error) {
	b := make([]byte, 16)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	parent := path.Dir(rel)
	name := ".brera-backup-" + hex.EncodeToString(b) + ".tmp"
	if parent == "." {
		return name, nil
	}
	return parent + "/" + name, nil
}

func backupMarkerName(backup string) string { return backup + ".meta" }

func (s *Server) createBackupMarker(marker, destination string) error {
	f, err := s.root.OpenFile(marker, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
	if err != nil {
		return err
	}
	content := base64.RawURLEncoding.EncodeToString([]byte(destination))
	_, writeErr := io.WriteString(f, content)
	syncErr := f.Sync()
	closeErr := f.Close()
	if err := errors.Join(writeErr, syncErr, closeErr); err != nil {
		_ = s.root.Remove(marker)
		_ = s.syncParent(marker)
		return err
	}
	if err := s.syncParent(marker); err != nil {
		_ = s.root.Remove(marker)
		_ = s.syncParent(marker)
		return err
	}
	return nil
}

func leaseBackupName(lease string) string { return lease + ".backup" }

func (s *Server) retainDeleteQuarantine(rel string) error {
	original, provenanceErr := s.deleteLeaseOriginal(rel)
	partial := s.deleteLeasePartial(rel)
	recovery, err := s.recoveryName(rel)
	if err != nil {
		return err
	}
	return retainRecovery(rel, recovery, original, partial, provenanceErr != nil, recoveryOps{
		create: func(name string) (recoveryFile, error) {
			return s.root.OpenFile(name, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
		},
		rename:      s.root.Rename,
		remove:      s.root.Remove,
		removeLease: s.removeDeleteLease,
		syncParent:  s.syncParent,
	})
}

func (s *Server) recoveryName(rel string) (string, error) {
	b := make([]byte, 16)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	parent := path.Dir(rel)
	name := "BRERA_RECOVERY_" + hex.EncodeToString(b)
	if parent == "." {
		return name, nil
	}
	return parent + "/" + name, nil
}

func (s *Server) removeRecoveryMetadata(rel string) error {
	err := s.root.Remove(rel + ".meta")
	if errors.Is(err, fs.ErrNotExist) {
		return nil
	}
	return err
}

func cleanupRecoveryMetadata(rel string, remove func(string) error) {
	_ = remove(rel)
}

func (s *Server) syncParent(rel string) error {
	dir, err := s.root.Open(path.Dir(rel))
	if err != nil {
		return err
	}
	syncErr := syncDirectory(dir)
	closeErr := dir.Close()
	return errors.Join(syncErr, closeErr)
}

type recoveryFile interface {
	io.Writer
	Sync() error
	Close() error
}

type recoveryOps struct {
	create      func(string) (recoveryFile, error)
	rename      func(string, string) error
	remove      func(string) error
	removeLease func(string) error
	syncParent  func(string) error
}

func retainRecovery(rel, recovery, original string, partial, provenanceUnavailable bool, ops recoveryOps) error {
	metadata := recovery + ".meta"
	created, err := writeRecoveryMetadata(metadata, original, partial, provenanceUnavailable, ops.create)
	if err != nil {
		if created {
			_ = ops.remove(metadata)
		}
		return err
	}
	if err := ops.syncParent(metadata); err != nil {
		_ = ops.remove(metadata)
		return err
	}
	if err := ops.rename(rel, recovery); err != nil {
		_ = ops.remove(metadata)
		return err
	}
	if err := ops.syncParent(recovery); err != nil {
		return err
	}
	if err := ops.removeLease(rel); err != nil {
		return err
	}
	return ops.syncParent(rel)
}

func writeRecoveryMetadata(name, original string, partial, provenanceUnavailable bool, create func(string) (recoveryFile, error)) (bool, error) {
	f, err := create(name)
	if err != nil {
		return false, err
	}
	content := original + "\n"
	if partial {
		content += "partial-delete\n"
	}
	if provenanceUnavailable {
		content += "provenance-unavailable\n"
	}
	_, writeErr := io.WriteString(f, content)
	syncErr := f.Sync()
	closeErr := f.Close()
	return true, errors.Join(writeErr, syncErr, closeErr)
}

func deleteLeaseName(rel string) string {
	return rel + ".lease"
}

func (s *Server) createDeleteLease(rel, original string) error {
	lease := deleteLeaseName(rel)
	return createLease(lease, original, leaseCreateOps{
		create: func(name string) (recoveryFile, error) {
			return s.root.OpenFile(name, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
		},
		remove:     s.root.Remove,
		syncParent: s.syncParent,
	})
}

type leaseCreateOps struct {
	create     func(string) (recoveryFile, error)
	remove     func(string) error
	syncParent func(string) error
}

func createLease(lease, original string, ops leaseCreateOps) error {
	f, err := ops.create(lease)
	if err != nil {
		return err
	}
	content := "active " + fmt.Sprint(time.Now().Add(deleteLeaseDuration).UnixNano()) + " " + base64.RawURLEncoding.EncodeToString([]byte(original))
	_, writeErr := io.WriteString(f, content)
	syncErr := f.Sync()
	closeErr := f.Close()
	if err := errors.Join(writeErr, syncErr, closeErr); err != nil {
		_ = ops.remove(lease)
		_ = ops.syncParent(lease)
		return err
	}
	if err := ops.syncParent(lease); err != nil {
		_ = ops.remove(lease)
		_ = ops.syncParent(lease)
		return err
	}
	return nil
}
func (s *Server) serveRecoveryMetadata(w http.ResponseWriter, r *http.Request, rel string) {
	if r.Method == methodPropfind {
		s.propfind(w, r, rel)
		return
	}
	if r.Method == http.MethodDelete {
		payload, ok := recoveryPayloadFromMetadata(rel)
		if !ok {
			http.NotFound(w, r)
			return
		}
		if _, err := s.root.Lstat(payload); errors.Is(err, fs.ErrNotExist) {
			s.delete(w, r, rel)
			return
		}
		w.Header().Set("Allow", "GET, HEAD, PROPFIND")
		http.Error(w, messageMethodNotAllowed, http.StatusMethodNotAllowed)
		return
	}
	if r.Method != http.MethodGet && r.Method != http.MethodHead {
		w.Header().Set("Allow", "GET, HEAD, PROPFIND")
		http.Error(w, messageMethodNotAllowed, http.StatusMethodNotAllowed)
		return
	}
	s.serveFile(w, r, rel)
}

func recoveryPayloadFromMetadata(rel string) (string, bool) {
	if len(rel) < len(".meta") || !strings.EqualFold(rel[len(rel)-len(".meta"):], ".meta") {
		return "", false
	}
	return rel[:len(rel)-len(".meta")], true
}

func (s *Server) removeTree(rel, ifMatch, ifNoneMatch string) error {
	lease := ""
	err := quarantineDeleteTree(rel, deleteTreeOps{
		validate: func(rel string) (fs.FileInfo, error) { return s.validateDeleteTree(context.Background(), rel) },
		precondition: func(name string) (bool, error) {
			_, matches, err := s.resourcePrecondition(name, ifMatch, ifNoneMatch)
			return matches, err
		},
		tempName: func(name string) (string, error) {
			temp, err := s.deleteTempName(name)
			if err != nil {
				return "", err
			}
			if err := s.createDeleteLease(temp, name); err != nil {
				return "", err
			}
			lease = temp
			return temp, nil
		},
		retain:   s.retainDeleteQuarantine,
		activate: s.activateDeleteLease,
		rename:   s.root.Rename,
		lstat:    s.root.Lstat,
		sameFile: os.SameFile,
		removeAll: func(temp string) error {
			err := s.removeAllWithDeleteLease(temp)
			if err != nil {
				err = errors.Join(err, s.markDeleteLeasePartial(temp))
			}
			return err
		},
	})
	if lease != "" && (err == nil || errors.Is(err, errDeleteRename)) {
		_ = s.removeDeleteLease(lease)
	}
	return err
}

type deleteTreeOps struct {
	validate     func(string) (fs.FileInfo, error)
	precondition func(string) (bool, error)
	tempName     func(string) (string, error)
	retain       func(string) error
	activate     func(string) error
	rename       func(string, string) error
	lstat        func(string) (fs.FileInfo, error)
	sameFile     func(fs.FileInfo, fs.FileInfo) bool
	removeAll    func(string) error
}

var errDeleteChanged = errors.New("delete target changed")
var errDeletePrecondition = errors.New("delete precondition failed")
var errRetainFailed = errors.New("retain delete quarantine failed")
var errDeleteRename = errors.New("rename delete quarantine failed")
var errDeleteRetry = errors.New("retry delete quarantine")
var errLeaseProvenance = errors.New("lease provenance unavailable")

func quarantineDeleteTree(rel string, ops deleteTreeOps) error {
	matches, err := ops.precondition(rel)
	if err != nil {
		return err
	}
	if !matches {
		return errDeletePrecondition
	}
	info, err := ops.validate(rel)
	if err != nil {
		return err
	}
	matches, err = ops.precondition(rel)
	if err != nil {
		return err
	}
	if !matches {
		return errDeletePrecondition
	}
	temp, err := ops.tempName(rel)
	if err != nil {
		return err
	}
	if path.Dir(temp) != path.Dir(rel) || !isPrivatePath(temp) {
		return errors.New("invalid delete quarantine")
	}
	if err := ops.rename(rel, temp); err != nil {
		return fmt.Errorf("%w: %w", errDeleteRename, err)
	}
	quarantined, err := ops.lstat(temp)
	if err != nil {
		return retainDeleteQuarantine(temp, fmt.Errorf("verify delete quarantine: %w", err), ops.retain)
	}
	if !ops.sameFile(info, quarantined) {
		return retainDeleteQuarantine(temp, errDeleteChanged, ops.retain)
	}
	matches, err = ops.precondition(temp)
	if err != nil {
		return retainDeleteQuarantine(temp, err, ops.retain)
	}
	if !matches {
		return retainDeleteQuarantine(temp, errDeletePrecondition, ops.retain)
	}
	if _, err := ops.validate(temp); err != nil {
		return retainDeleteQuarantine(temp, err, ops.retain)
	}
	matches, err = ops.precondition(temp)
	if err != nil {
		return retainDeleteQuarantine(temp, err, ops.retain)
	}
	if !matches {
		return retainDeleteQuarantine(temp, errDeletePrecondition, ops.retain)
	}
	if err := ops.activate(temp); err != nil {
		return retainDeleteQuarantine(temp, err, ops.retain)
	}
	if err := ops.removeAll(temp); err != nil {
		return fmt.Errorf("%w: %w", errDeleteRetry, err)
	}
	return nil
}

func retainDeleteQuarantine(temp string, cause error, retain func(string) error) error {
	if err := retain(temp); err != nil {
		return fmt.Errorf("%w: %w (retain delete quarantine: %v)", errRetainFailed, cause, err)
	}
	return cause
}

func (s *Server) validateDeleteTree(ctx context.Context, rel string) (fs.FileInfo, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	if s.cleanupStopped() {
		return nil, context.Canceled
	}
	if isBackupMarkerName(path.Base(rel)) || hasHexNonce(path.Base(rel), ".brera-backup-", ".tmp") {
		return nil, errBackupVerification
	}
	if s.isReserved(rel) {
		return nil, errReserved
	}
	linked, err := s.hasSymlinkComponent(rel)
	if err != nil {
		return nil, err
	}
	if linked {
		return nil, errUnsafeFile
	}
	info, err := s.root.Lstat(rel)
	if err != nil {
		return nil, err
	}
	if info.Mode()&os.ModeSymlink != 0 || (!info.IsDir() && !info.Mode().IsRegular()) {
		return nil, errUnsafeFile
	}
	if !info.IsDir() {
		return info, nil
	}
	dir, err := s.root.Open(rel)
	if err != nil {
		return nil, err
	}
	defer dir.Close()
	for {
		if s.cleanupStopped() {
			return nil, context.Canceled
		}
		children, readErr := dir.ReadDir(64)
		for _, child := range children {
			if s.cleanupStopped() {
				return nil, context.Canceled
			}
			if _, err := s.validateDeleteTree(ctx, path.Join(rel, child.Name())); err != nil {
				return nil, err
			}
		}
		if errors.Is(readErr, io.EOF) || (readErr == nil && len(children) == 0) {
			break
		}
		if readErr != nil {
			return nil, fmt.Errorf("%w: %v", errReadDirectory, readErr)
		}
	}
	return info, nil
}

func (s *Server) activateDeleteLease(rel string) error {
	original, err := s.deleteLeaseOriginal(rel)
	if err != nil {
		return err
	}
	return s.writeDeleteLease(rel, "active", original)
}

func (s *Server) markDeleteLeasePartial(rel string) error {
	original, err := s.deleteLeaseOriginal(rel)
	if err != nil {
		return err
	}
	return s.writeDeleteLease(rel, "partial", original)
}

func (s *Server) writeDeleteLease(rel, state, original string) error {
	temp, err := s.leaseTempName(rel)
	if err != nil {
		return err
	}
	defer s.root.Remove(temp)
	f, err := s.root.OpenFile(temp, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
	if err != nil {
		return err
	}
	content := state + " "
	if state == "active" {
		content += fmt.Sprint(time.Now().Add(deleteLeaseDuration).UnixNano()) + " "
	}
	content += base64.RawURLEncoding.EncodeToString([]byte(original))
	_, writeErr := io.WriteString(f, content)
	syncErr := f.Sync()
	closeErr := f.Close()
	if err := errors.Join(writeErr, syncErr, closeErr); err != nil {
		return err
	}
	if err := s.syncParent(temp); err != nil {
		return err
	}
	lease := deleteLeaseName(rel)
	info, err := s.root.Lstat(lease)
	exists := err == nil
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		return err
	}
	if exists && !info.Mode().IsRegular() {
		return errUnsafeFile
	}
	if err := s.replaceLease(temp, lease, exists); err != nil {
		return err
	}
	return s.syncParent(lease)
}

func (s *Server) leaseTempName(rel string) (string, error) {
	b := make([]byte, 16)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	return path.Join(path.Dir(rel), ".brera-lease-temp-"+hex.EncodeToString(b)+".tmp"), nil
}

func (s *Server) deleteLeaseOriginal(rel string) (string, error) {
	parts, err := s.readDeleteLease(rel)
	if err != nil {
		return "", fmt.Errorf("%w: %v", errLeaseProvenance, err)
	}
	if (len(parts) != 3 || parts[0] != "active") && (len(parts) != 2 || parts[0] != "partial") {
		return "", errLeaseProvenance
	}
	if len(parts) == 2 && parts[0] == "active" {
		return "", errLeaseProvenance
	}
	original, err := base64.RawURLEncoding.DecodeString(parts[len(parts)-1])
	if err != nil {
		return "", fmt.Errorf("%w: decode lease", errLeaseProvenance)
	}
	return string(original), nil
}

func (s *Server) deleteLeasePartial(rel string) bool {
	parts, err := s.readDeleteLease(rel)
	if err != nil {
		return true
	}
	if len(parts) == 2 && parts[0] == "partial" {
		return true
	}
	if len(parts) == 3 && parts[0] == "active" {
		deadline, err := parseLeaseDeadline(parts[1])
		return err != nil || !time.Now().Before(deadline)
	}
	return true
}

func (s *Server) removeDeleteLease(rel string) error {
	err := s.root.Remove(deleteLeaseName(rel))
	if errors.Is(err, fs.ErrNotExist) {
		return nil
	}
	return err
}

func (s *Server) removeAllWithDeleteLease(rel string) error {
	stop := make(chan struct{})
	done := make(chan struct{})
	go func() {
		defer close(done)
		ticker := time.NewTicker(deleteLeaseDuration / 3)
		defer ticker.Stop()
		for {
			select {
			case <-ticker.C:
				_ = s.activateDeleteLease(rel)
			case <-stop:
				return
			}
		}
	}()
	err := s.root.RemoveAll(rel)
	close(stop)
	<-done
	return err
}

func (s *Server) deleteLeaseActive(rel string) bool {
	parts, err := s.readDeleteLease(rel)
	if err != nil {
		return false
	}
	if (len(parts) != 2 && len(parts) != 3) || parts[0] != "active" {
		return false
	}
	deadline, err := parseLeaseDeadline(parts[1])
	return err == nil && time.Now().Before(deadline)
}

func (s *Server) readDeleteLease(rel string) ([]string, error) {
	lease := deleteLeaseName(rel)
	info, err := s.root.Lstat(lease)
	if err != nil {
		return nil, err
	}
	if !info.Mode().IsRegular() {
		return nil, errUnsafeFile
	}
	f, err := openRegularCandidate(s.root, lease)
	if err != nil {
		return nil, err
	}
	opened, statErr := f.Stat()
	if statErr != nil || !opened.Mode().IsRegular() || !os.SameFile(info, opened) {
		f.Close()
		return nil, errors.Join(statErr, errUnsafeFile)
	}
	data, readErr := io.ReadAll(io.LimitReader(f, maxDeleteLeaseSize+1))
	closeErr := f.Close()
	if err := errors.Join(readErr, closeErr); err != nil {
		return nil, err
	}
	if len(data) > maxDeleteLeaseSize {
		return nil, errors.New("delete lease too large")
	}
	return strings.Fields(string(data)), nil
}

func parseLeaseDeadline(value string) (time.Time, error) {
	var nanos int64
	if _, err := fmt.Sscan(value, &nanos); err != nil {
		return time.Time{}, err
	}
	return time.Unix(0, nanos), nil
}

func (s *Server) queueCleanupParent(rel string) {
	s.cleanupMu.Lock()
	for _, queued := range s.cleanupQueue {
		if queued == rel {
			s.cleanupMu.Unlock()
			return
		}
	}
	s.cleanupQueue = append(s.cleanupQueue, rel)
	s.cleanupMu.Unlock()
	select {
	case s.cleanupWake <- struct{}{}:
	default:
	}
}

func (s *Server) cleanupDeleteQuarantinesAt(ctx context.Context, rel string) (incomplete bool) {
	ctx, cancel := context.WithTimeout(ctx, cleanupBatchBudget)
	defer cancel()
	if ctx.Err() != nil || s.cleanupStopped() {
		return
	}
	dir, err := s.root.Open(rel)
	if err != nil {
		return
	}
	defer dir.Close()
	children, readErr := dir.ReadDir(63)
	if readErr == nil && ctx.Err() == nil {
		var last []os.DirEntry
		last, readErr = dir.ReadDir(1)
		children = append(children, last...)
		incomplete = len(last) > 0
	} else if ctx.Err() != nil {
		incomplete = true
	}
	for _, child := range children {
		if ctx.Err() != nil || s.cleanupStopped() {
			incomplete = true
			return
		}
		name := child.Name()
		if !isOwnedDeleteQuarantineName(name) && !isDeleteLeaseName(name) {
			continue
		}
		captured, err := child.Info()
		if err != nil {
			continue
		}
		childRel := path.Join(rel, name)
		// Recursive validation and case-insensitive lease recovery run in the background.
		if isOwnedDeleteQuarantineName(name) {
			if !captured.Mode().IsRegular() {
				incomplete = true
				continue
			}
			if _, err := s.root.Lstat(deleteLeaseName(childRel)); err != nil {
				incomplete = true
				continue
			}
		}
		release, err := lockMutation(ctx, s.root)
		if err != nil {
			incomplete = true
			return
		}
		if ctx.Err() != nil || !s.mu.TryLock() {
			release()
			incomplete = true
			return
		}
		current, statErr := s.root.Lstat(childRel)
		if isOwnedDeleteQuarantineName(name) {
			if _, err := s.root.Lstat(deleteLeaseName(childRel)); err != nil {
				s.mu.Unlock()
				release()
				incomplete = true
				continue
			}
		}
		if ctx.Err() == nil && statErr == nil && os.SameFile(captured, current) {
			s.cleanupDeleteQuarantineEntryLocked(childRel, name)
		} else if ctx.Err() != nil {
			incomplete = true
		}
		s.mu.Unlock()
		release()
	}
	if readErr != nil && !errors.Is(readErr, io.EOF) {
		incomplete = true
	}
	return
}

func (s *Server) cleanupLeaseBatch() bool {
	if s.cleanupStopped() {
		s.closeCleanupDir()
		return true
	}
	var entries []cleanupEntry
	var rel string
	var err error
	var done bool
	artifactScan := false
	s.cleanupMu.Lock()
	if len(s.cleanupPending) > 0 {
		entries = s.cleanupPending
		rel = s.cleanupPendingRel
		artifactScan = s.cleanupPendingArtifact
		s.cleanupPending = nil
		s.cleanupPendingRel = ""
		s.cleanupPendingArtifact = false
	}
	s.cleanupMu.Unlock()
	if entries == nil {
		entries, rel, err, done = s.readCleanupEntries()
		if done {
			entries, rel, err, done = s.readCleanupArtifacts()
			artifactScan = true
			if done {
				// Keep completion serialized with mutations, even when no artifact
				// needed removal.
				s.mu.Lock()
				defer s.mu.Unlock()
				return true
			}
		}
	}
	if s.cleanupStopped() {
		s.closeCleanupDir()
		return true
	}
	started := time.Now()
	for index, entry := range entries {
		if s.cleanupStopped() {
			s.closeCleanupDir()
			return true
		}
		if index > 0 && time.Since(started) >= cleanupBatchBudget {
			s.cleanupMu.Lock()
			s.cleanupPending = append(s.cleanupPending[:0], entries[index:]...)
			s.cleanupPendingRel = rel
			s.cleanupPendingArtifact = artifactScan
			s.cleanupMu.Unlock()
			return false
		}
		if entry.info == nil {
			continue
		}
		name := entry.dirEntry.Name()
		childRel := name
		if rel != "." {
			childRel = path.Join(rel, childRel)
		}
		_, leaseBackup := leaseBackupTarget(childRel)
		needsMutationLock := isOwnedDeleteQuarantineName(name) || isDeleteLeaseName(name) || leaseBackup || isBackupMarkerName(name) || isLeaseArtifactName(name)
		if !needsMutationLock && (artifactScan || !entry.info.IsDir()) {
			continue
		}
		var release func()
		if needsMutationLock {
			ctx, cancel := context.WithTimeout(context.Background(), cleanupBatchBudget)
			var lockErr error
			release, lockErr = lockMutation(ctx, s.root)
			cancel()
			if lockErr != nil {
				if errors.Is(lockErr, context.DeadlineExceeded) {
					s.cleanupMu.Lock()
					s.cleanupPending = append(s.cleanupPending[:0], entries[index:]...)
					s.cleanupPendingRel = rel
					s.cleanupPendingArtifact = artifactScan
					s.cleanupMu.Unlock()
					return false
				}
				continue
			}
		}
		s.mu.Lock()
		current, statErr := s.root.Lstat(childRel)
		if statErr != nil || !os.SameFile(entry.info, current) {
			s.mu.Unlock()
			if release != nil {
				release()
			}
			continue
		}
		s.cleanupDeleteQuarantineEntryLocked(childRel, name)
		if lease, ok := leaseBackupTarget(childRel); ok {
			_ = s.recoverLeaseBackupPathLocked(lease, childRel)
		}
		if isBackupMarkerName(name) {
			s.recoverBackupMarkerLocked(context.Background(), childRel)
		}
		info, statErr := s.root.Lstat(childRel)
		if isLeaseArtifactName(name) && statErr == nil && info.Mode().IsRegular() && time.Since(info.ModTime()) >= standaloneLeaseGrace {
			_ = s.root.Remove(childRel)
		}
		s.mu.Unlock()
		if release != nil {
			release()
		}
		if !artifactScan && statErr == nil && info.IsDir() && info.Mode()&os.ModeSymlink == 0 && !isOwnedDeleteQuarantineName(name) {
			s.cleanupMu.Lock()
			s.cleanupQueue = append(s.cleanupQueue, childRel)
			s.cleanupMu.Unlock()
		}
	}
	_ = err
	return false
}

func (s *Server) readCleanupEntries() ([]cleanupEntry, string, error, bool) {
	s.cleanupMu.Lock()
	defer s.cleanupMu.Unlock()
	for {
		for s.cleanupDir == nil && len(s.cleanupQueue) > 0 {
			s.cleanupRel, s.cleanupQueue = s.cleanupQueue[0], s.cleanupQueue[1:]
			dir, err := s.root.Open(s.cleanupRel)
			if err != nil {
				s.cleanupRel = ""
				continue
			}
			s.cleanupDir = dir
		}
		if s.cleanupDir == nil {
			return nil, "", nil, true
		}
		rel := s.cleanupRel
		dirEntries, err := s.cleanupDir.ReadDir(64)
		entries := captureCleanupEntries(dirEntries)
		if errors.Is(err, io.EOF) || (err == nil && len(dirEntries) == 0) {
			_ = s.cleanupDir.Close()
			s.cleanupDir = nil
			s.cleanupRel = ""
			if len(dirEntries) == 0 {
				continue
			}
		} else if err != nil {
			_ = s.cleanupDir.Close()
			s.cleanupDir = nil
			s.cleanupRel = ""
		}
		return entries, rel, err, false
	}
}

func captureCleanupEntries(entries []os.DirEntry) []cleanupEntry {
	captured := make([]cleanupEntry, 0, len(entries))
	for _, entry := range entries {
		info, err := entry.Info()
		if err != nil {
			continue
		}
		captured = append(captured, cleanupEntry{dirEntry: entry, info: info})
	}
	return captured
}

func (s *Server) readCleanupArtifacts() ([]cleanupEntry, string, error, bool) {
	s.cleanupMu.Lock()
	defer s.cleanupMu.Unlock()
	if s.cleanupArtifactsDone {
		return nil, ".", nil, true
	}
	if s.cleanupArtifactDir == nil {
		dir, err := s.root.Open(".")
		if err != nil {
			s.cleanupArtifactsDone = true
			return nil, ".", err, true
		}
		s.cleanupArtifactDir = dir
	}
	dirEntries, err := s.cleanupArtifactDir.ReadDir(64)
	entries := captureCleanupEntries(dirEntries)
	if errors.Is(err, io.EOF) || (err == nil && len(dirEntries) == 0) {
		_ = s.cleanupArtifactDir.Close()
		s.cleanupArtifactDir = nil
		s.cleanupArtifactsDone = true
		if len(dirEntries) == 0 {
			return entries, ".", err, true
		}
	} else if err != nil {
		_ = s.cleanupArtifactDir.Close()
		s.cleanupArtifactDir = nil
		s.cleanupArtifactsDone = true
	}
	return entries, ".", err, false
}

func (s *Server) cleanupDeleteQuarantineEntryLocked(rel, name string) {
	if isOwnedDeleteQuarantineName(name) {
		lease := deleteLeaseName(rel)
		if _, err := s.root.Lstat(lease); errors.Is(err, fs.ErrNotExist) {
			_ = s.recoverLeaseBackupAnyCaseLocked(lease)
		}
	}
	if isOwnedDeleteQuarantineName(name) && !s.deleteLeaseActive(rel) {
		if _, err := s.validateDeleteTree(context.Background(), rel); err == nil || errors.Is(err, errBackupVerification) {
			_ = s.retainDeleteQuarantine(rel)
		}
		return
	}
	if isDeleteLeaseName(name) {
		s.cleanupStandaloneDeleteLease(rel)
	}
}

func (s *Server) closeCleanupDirLocked() {
	if s.cleanupDir != nil {
		_ = s.cleanupDir.Close()
		s.cleanupDir = nil
	}
	if s.cleanupArtifactDir != nil {
		_ = s.cleanupArtifactDir.Close()
		s.cleanupArtifactDir = nil
	}
	s.cleanupRel = ""
	s.cleanupPending = nil
	s.cleanupPendingRel = ""
	s.cleanupPendingArtifact = false
}

func (s *Server) closeCleanupDir() {
	s.cleanupMu.Lock()
	defer s.cleanupMu.Unlock()
	s.closeCleanupDirLocked()
}

func (s *Server) cleanupStopped() bool {
	select {
	case <-s.cleanupStop:
		return true
	default:
		return false
	}
}

func (s *Server) cleanupStandaloneDeleteLease(lease string) {
	info, err := s.root.Lstat(lease)
	if err != nil || !info.Mode().IsRegular() || time.Since(info.ModTime()) < standaloneLeaseGrace {
		return
	}
	target, ok := deleteLeaseTarget(lease)
	if !ok {
		return
	}
	if _, err := s.root.Lstat(target); err == nil || !errors.Is(err, fs.ErrNotExist) {
		return
	}
	_ = s.root.Remove(lease)
}

func (s *Server) recoverBackupMarkerLocked(ctx context.Context, marker string) {
	backup, destination, _, err := s.backupMarkerDestination(marker)
	if err != nil {
		return
	}
	backupInfo, err := s.root.Lstat(backup)
	if errors.Is(err, fs.ErrNotExist) {
		if s.root.Remove(marker) == nil {
			_ = s.syncParent(marker)
		}
		return
	}
	if err != nil || backupInfo.Mode()&os.ModeSymlink != 0 || (!backupInfo.Mode().IsRegular() && !backupInfo.IsDir()) {
		return
	}
	_, destinationErr := s.root.Lstat(destination)
	if !errors.Is(destinationErr, fs.ErrNotExist) {
		return
	}
	if ambiguous, err := s.hasAmbiguousTrackedBackup(ctx, marker, destination); err != nil || ambiguous {
		return
	}
	if ctx.Err() != nil {
		return
	}
	if err := s.validateMutationPath(destination); err != nil {
		return
	}
	if err := renameNoReplace(s.root, backup, destination); err != nil {
		return
	}
	if err := s.syncParent(destination); err != nil {
		return
	}
	if s.root.Remove(marker) == nil {
		_ = s.syncParent(marker)
	}
}

func (s *Server) hasAmbiguousTrackedBackup(ctx context.Context, marker, destination string) (bool, error) {
	ctx, cancel := context.WithTimeout(ctx, privateAliasScanTimeout)
	defer cancel()
	ambiguous := false
	err := s.walkTrackedBackups(ctx, path.Dir(marker), func(other, backup string, info fs.FileInfo) (bool, error) {
		if other == marker {
			return false, nil
		}
		if info.Mode()&os.ModeSymlink != 0 || (!info.Mode().IsRegular() && !info.IsDir()) {
			ambiguous = true
			return true, nil
		}
		_, otherDestination, _, err := s.backupMarkerDestination(other)
		if err != nil {
			ambiguous = true
			return true, nil
		}
		if !strings.EqualFold(otherDestination, destination) {
			return false, nil
		}
		otherInfo, err := s.root.Lstat(otherDestination)
		if err != nil || otherInfo.Mode()&os.ModeSymlink != 0 {
			ambiguous = true
			return true, nil
		}
		return false, nil
	})
	return ambiguous, err
}

var errBackupVerification = errors.New("backup recovery verification unavailable")

func (s *Server) recoverReadBackups(ctx context.Context, rel string, directory bool) error {
	release, err := lockMutation(ctx, s.root)
	if err != nil {
		return err
	}
	defer release()
	s.mu.Lock()
	defer s.mu.Unlock()
	if directory {
		return s.recoverDirectoryBackups(ctx, rel)
	}
	return s.recoverPendingBackups(ctx, rel)
}

func (s *Server) recoverPendingBackups(ctx context.Context, rel string) error {
	current := ""
	for _, part := range strings.Split(rel, "/") {
		if current == "" {
			current = part
		} else {
			current += "/" + part
		}
		info, err := s.root.Lstat(current)
		if err == nil {
			if info.Mode()&os.ModeSymlink != 0 {
				return errUnsafeFile
			}
			continue
		}
		if !errors.Is(err, fs.ErrNotExist) {
			return err
		}
		if err := s.recoverDirectoryBackups(ctx, path.Dir(current)); err != nil {
			return err
		}
		if _, err = s.root.Lstat(current); errors.Is(err, fs.ErrNotExist) {
			return nil
		} else if err != nil {
			return err
		}
	}
	return nil
}

func (s *Server) walkTrackedBackups(ctx context.Context, parent string, visit func(string, string, fs.FileInfo) (bool, error)) error {
	dir, err := s.root.Open(parent)
	if err != nil {
		return err
	}
	defer dir.Close()
	scanned := 0
	for {
		if err := ctx.Err(); err != nil {
			return errors.Join(errBackupVerification, err)
		}
		entries, readErr := dir.ReadDir(64)
		for _, entry := range entries {
			scanned++
			if scanned > maxPrivateAliasEntries || ctx.Err() != nil {
				return errors.Join(errBackupVerification, ctx.Err())
			}
			if !isBackupMarkerName(entry.Name()) {
				continue
			}
			marker := path.Join(parent, entry.Name())
			backup := marker[:len(marker)-len(".meta")]
			info, err := s.root.Lstat(backup)
			if errors.Is(err, fs.ErrNotExist) {
				continue
			}
			if err != nil {
				return errors.Join(errBackupVerification, err)
			}
			stop, err := visit(marker, backup, info)
			if err != nil {
				return err
			}
			if stop {
				return nil
			}
		}
		if errors.Is(readErr, io.EOF) || (readErr == nil && len(entries) == 0) {
			return nil
		}
		if readErr != nil {
			return errors.Join(errBackupVerification, readErr)
		}
	}
}

func (s *Server) recoverDirectoryBackups(ctx context.Context, parent string) error {
	ctx, cancel := context.WithTimeout(ctx, privateAliasScanTimeout)
	defer cancel()
	type pendingBackup struct {
		backup, marker, destination string
	}
	var pending []pendingBackup
	seen := make(map[string]struct{})
	err := s.walkTrackedBackups(ctx, parent, func(marker, backup string, info fs.FileInfo) (bool, error) {
		_, savedDestination, _, err := s.backupMarkerDestination(marker)
		if err != nil {
			return false, errors.Join(errBackupVerification, err)
		}
		if _, err := s.root.Lstat(savedDestination); err == nil {
			return false, nil
		} else if !errors.Is(err, fs.ErrNotExist) {
			return false, errors.Join(errBackupVerification, err)
		}
		if info.Mode()&os.ModeSymlink != 0 || (!info.Mode().IsRegular() && !info.IsDir()) {
			return false, errBackupVerification
		}
		key := strings.Map(func(r rune) rune {
			min := r
			for next := unicode.SimpleFold(r); next != r; next = unicode.SimpleFold(next) {
				if next < min {
					min = next
				}
			}
			return min
		}, savedDestination)
		if _, exists := seen[key]; exists {
			return false, errBackupVerification
		}
		seen[key] = struct{}{}
		pending = append(pending, pendingBackup{backup, marker, savedDestination})
		return false, nil
	})
	if err != nil {
		return err
	}
	for _, entry := range pending {
		if err := s.validateMutationPath(entry.destination); err != nil {
			return errors.Join(errBackupVerification, err)
		}
		if err := renameNoReplace(s.root, entry.backup, entry.destination); err != nil {
			return errors.Join(errBackupVerification, err)
		}
		if err := s.syncParent(entry.destination); err != nil {
			return err
		}
		if err := s.root.Remove(entry.marker); err != nil && !errors.Is(err, fs.ErrNotExist) {
			return err
		}
		if err := s.syncParent(entry.marker); err != nil {
			return err
		}
	}
	return nil
}

func (s *Server) settleTrackedBackupBeforeRemoval(ctx context.Context, rel string) error {
	info, err := s.root.Lstat(rel)
	if errors.Is(err, fs.ErrNotExist) {
		return nil
	}
	if err != nil {
		return err
	}
	if info.Mode()&os.ModeSymlink != 0 {
		return errUnsafeFile
	}
	ctx, cancel := context.WithTimeout(ctx, privateAliasScanTimeout)
	defer cancel()
	var foundMarker, foundBackup string
	err = s.walkTrackedBackups(ctx, path.Dir(rel), func(marker, backup string, backupInfo fs.FileInfo) (bool, error) {
		_, destination, relocated, err := s.backupMarkerDestination(marker)
		if err != nil {
			return false, errors.Join(errBackupVerification, err)
		}
		destinationInfo, err := s.root.Lstat(destination)
		if errors.Is(err, fs.ErrNotExist) {
			return false, nil
		}
		if err != nil || destinationInfo.Mode()&os.ModeSymlink != 0 {
			return false, errors.Join(errBackupVerification, err)
		}
		if !os.SameFile(info, destinationInfo) {
			return false, nil
		}
		if relocated || foundMarker != "" || backupInfo.Mode()&os.ModeSymlink != 0 || (!backupInfo.Mode().IsRegular() && !backupInfo.IsDir()) {
			return false, errBackupVerification
		}
		foundMarker, foundBackup = marker, backup
		return false, nil
	})
	if err != nil || foundMarker == "" {
		return err
	}
	s.recoverBackupMarkerLocked(ctx, foundMarker)
	if _, err := s.root.Lstat(foundBackup); errors.Is(err, fs.ErrNotExist) {
		return nil
	} else {
		return errors.Join(errBackupVerification, err)
	}
}

func (s *Server) backupMarkerDestination(marker string) (string, string, bool, error) {
	if !isBackupMarkerName(path.Base(marker)) {
		return "", "", false, errors.New("invalid backup marker")
	}
	backup := marker[:len(marker)-len(".meta")]
	markerInfo, err := s.root.Lstat(marker)
	if err != nil || !markerInfo.Mode().IsRegular() {
		return "", "", false, errors.Join(err, errUnsafeFile)
	}
	f, err := openRegularCandidate(s.root, marker)
	if err != nil {
		return "", "", false, err
	}
	openedInfo, statErr := f.Stat()
	if statErr != nil || !openedInfo.Mode().IsRegular() || !os.SameFile(markerInfo, openedInfo) {
		f.Close()
		return "", "", false, errors.Join(statErr, errUnsafeFile)
	}
	data, readErr := io.ReadAll(io.LimitReader(f, maxBackupMarkerSize+1))
	closeErr := f.Close()
	if err := errors.Join(readErr, closeErr); err != nil || len(data) > maxBackupMarkerSize {
		return "", "", false, errors.Join(err, errors.New("invalid backup marker"))
	}
	decoded, err := base64.RawURLEncoding.DecodeString(string(data))
	if err != nil {
		return "", "", false, err
	}
	destination := string(decoded)
	canonical, err := requestPath(destination)
	if err != nil || canonical != destination || destination == "." {
		return "", "", false, errors.New("invalid backup destination")
	}
	parent := path.Dir(backup)
	if err := s.validateMutationPath(parent); err != nil {
		return "", "", false, err
	}
	relocated := path.Dir(destination) != parent
	if relocated {
		if s.validateMutationPath(path.Dir(destination)) == nil {
			left, leftErr := s.root.Stat(path.Dir(destination))
			right, rightErr := s.root.Stat(parent)
			if leftErr == nil && rightErr == nil && os.SameFile(left, right) {
				relocated = false
			}
		}
	}
	if relocated {
		destination = path.Join(parent, path.Base(destination))
	}
	if s.isUnavailableDAVPath(destination) || isRecoveryNamespace(destination) {
		return "", "", false, errors.New("invalid backup destination")
	}
	return backup, destination, relocated, nil
}

func (s *Server) recoverLeaseBackupLocked(lease string) error {
	return s.recoverLeaseBackupPathLocked(lease, leaseBackupName(lease))
}

func (s *Server) recoverLeaseBackupAnyCaseLocked(lease string) error {
	want := leaseBackupName(lease)
	if _, err := s.root.Lstat(want); err == nil {
		return s.recoverLeaseBackupPathLocked(lease, want)
	} else if !errors.Is(err, fs.ErrNotExist) {
		return err
	}
	dir, err := s.root.Open(path.Dir(want))
	if err != nil {
		return err
	}
	defer dir.Close()
	var backup string
	for {
		entries, readErr := dir.ReadDir(64)
		for _, entry := range entries {
			if !strings.EqualFold(entry.Name(), path.Base(want)) {
				continue
			}
			if backup != "" {
				return errors.New("ambiguous lease backup")
			}
			backup = entry.Name()
			if parent := path.Dir(want); parent != "." {
				backup = path.Join(parent, backup)
			}
		}
		if errors.Is(readErr, io.EOF) || (readErr == nil && len(entries) == 0) {
			break
		}
		if readErr != nil {
			return readErr
		}
	}
	if backup == "" {
		return nil
	}
	return s.recoverLeaseBackupPathLocked(lease, backup)
}

func (s *Server) recoverLeaseBackupPathLocked(lease, backup string) error {
	backupInfo, err := s.root.Lstat(backup)
	if errors.Is(err, fs.ErrNotExist) {
		return nil
	}
	if err != nil {
		return err
	}
	if !backupInfo.Mode().IsRegular() {
		return errUnsafeFile
	}
	leaseInfo, err := s.root.Lstat(lease)
	if errors.Is(err, fs.ErrNotExist) {
		if err := s.root.Rename(backup, lease); err != nil {
			return err
		}
		return s.syncParent(lease)
	}
	if err != nil {
		return err
	}
	if !leaseInfo.Mode().IsRegular() {
		return errUnsafeFile
	}
	if err := s.root.Remove(backup); err != nil {
		return err
	}
	return s.syncParent(lease)
}

func leaseBackupTarget(backup string) (string, bool) {
	if !isLeaseBackupName(path.Base(backup)) {
		return "", false
	}
	return backup[:len(backup)-len(".backup")], true
}

func deleteLeaseTarget(lease string) (string, bool) {
	if len(lease) < len(".lease") || !strings.EqualFold(lease[len(lease)-len(".lease"):], ".lease") {
		return "", false
	}
	return lease[:len(lease)-len(".lease")], true
}

func (s *Server) tempName(rel string) (string, error) {
	b := make([]byte, 16)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	parent := path.Dir(rel)
	name := ".brera-put-" + hex.EncodeToString(b) + ".tmp"
	if parent == "." {
		return name, nil
	}
	return parent + "/" + name, nil
}
