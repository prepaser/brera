package launcher

import (
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"net/http"
	"net/url"
	"os"
	"path"
	"runtime"
	"strings"
)

func (s *Server) validateMutationPath(rel string) error {
	if rel == "." {
		return nil
	}
	parts := strings.Split(rel, "/")
	current := ""
	for index, part := range parts {
		if current == "" {
			current = part
		} else {
			current += "/" + part
		}
		info, err := s.root.Lstat(current)
		if errors.Is(err, fs.ErrNotExist) && index == len(parts)-1 {
			return nil
		}
		if err != nil {
			return err
		}
		if info.Mode()&os.ModeSymlink != 0 {
			return errUnsafeFile
		}
	}
	return nil
}

func (s *Server) put(w http.ResponseWriter, r *http.Request, rel string) {
	if rel == "." {
		http.Error(w, "cannot write root", http.StatusConflict)
		return
	}
	if isRecoveryNamespace(rel) {
		http.Error(w, "cannot replace recovery payload", http.StatusForbidden)
		return
	}
	if r.ContentLength > maxPutSize {
		http.Error(w, "payload too large", http.StatusRequestEntityTooLarge)
		return
	}
	ifMatch := r.Header.Get(headerIfMatch)
	ifNoneMatch := r.Header.Get(headerIfNoneMatch)
	s.mu.RLock()
	exists, matches, err := s.putPrecondition(rel, ifMatch, ifNoneMatch)
	s.mu.RUnlock()
	if errors.Is(err, fs.ErrNotExist) || (err == nil && !exists && !matches) {
		err = func() error {
			release, err := lockMutation(r.Context(), s.root)
			if err != nil {
				return err
			}
			defer release()
			s.mu.Lock()
			defer s.mu.Unlock()
			if err := s.recoverPendingBackups(r.Context(), rel); err != nil {
				return err
			}
			_, matches, err = s.putPrecondition(rel, ifMatch, ifNoneMatch)
			return err
		}()
	}
	if err != nil {
		s.writeFSError(w, err)
		return
	}
	if !matches {
		http.Error(w, messagePrecondition, http.StatusPreconditionFailed)
		return
	}
	temp, ok := s.receivePut(w, r, rel)
	if !ok {
		return
	}
	defer temp.remove()
	release, err := lockMutation(r.Context(), s.root)
	if err != nil {
		s.writeFSError(w, err)
		return
	}
	defer release()
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := s.recoverPendingBackups(r.Context(), rel); err != nil {
		s.writeFSError(w, err)
		return
	}
	if err := s.validateMutationPath(rel); err != nil {
		s.writeFSError(w, err)
		return
	}
	exists, matches, err = s.putPrecondition(rel, ifMatch, ifNoneMatch)
	if err != nil {
		s.writeFSError(w, err)
		return
	}
	if !matches {
		http.Error(w, messagePrecondition, http.StatusPreconditionFailed)
		return
	}
	if !temp.current(s.root) {
		http.Error(w, "upload directory changed", http.StatusConflict)
		return
	}
	if r.Context().Err() != nil {
		return
	}
	created := !exists
	if err := publishPut(temp.path, rel, exists, putPublishOps{
		preserveMode: s.preserveReplacementMode,
		replace:      s.replace,
		syncParent:   s.syncParent,
	}); err != nil {
		if !exists && errors.Is(err, fs.ErrExist) {
			http.Error(w, messagePrecondition, http.StatusPreconditionFailed)
			return
		}
		s.writeFSError(w, err)
		return
	}
	w.Header().Set("ETag", temp.etag)
	w.WriteHeader(putStatus(created))
}

func putStatus(created bool) int {
	if created {
		return http.StatusCreated
	}
	return http.StatusNoContent
}

type putPublishOps struct {
	preserveMode func(string, string, bool) error
	replace      func(string, string, bool) error
	syncParent   func(string) error
}

func publishPut(source, destination string, exists bool, ops putPublishOps) error {
	if err := ops.preserveMode(source, destination, exists); err != nil {
		return err
	}
	if err := ops.replace(source, destination, exists); err != nil {
		return err
	}
	return ops.syncParent(destination)
}

func (s *Server) putPrecondition(rel, ifMatch, ifNoneMatch string) (bool, bool, error) {
	if err := s.validateMutationPath(rel); err != nil {
		return false, false, err
	}
	f, info, err := s.openRegular(rel)
	if errors.Is(err, fs.ErrNotExist) {
		return false, matchesIfMatch(ifMatch, "", false) && matchesIfNoneMatch(ifNoneMatch, "", false), nil
	}
	if err != nil {
		return false, false, err
	}
	defer f.Close()
	releaseGuard := acquireSnapshotGuard(f)
	if releaseGuard != nil {
		defer releaseGuard()
	}
	_, matches, err := evaluateFilePrecondition(ifMatch, ifNoneMatch, func() (string, error) {
		etag, err := fileETag(f)
		if err != nil {
			return "", err
		}
		if err := verifyCapturedRevision(f, info, etag, releaseGuard != nil); err != nil {
			return "", err
		}
		if !s.currentRegularFile(rel, f, info) {
			return "", errSnapshotChanged
		}
		return etag, nil
	})
	return true, matches, err
}

type receivedPut struct {
	path string
	name string
	root *os.Root
	etag string
}

func (p *receivedPut) current(root *os.Root) bool {
	pathInfo, pathErr := root.Lstat(p.path)
	openedInfo, openedErr := p.root.Lstat(p.name)
	return pathErr == nil && openedErr == nil && pathInfo.Mode().IsRegular() && openedInfo.Mode().IsRegular() && os.SameFile(pathInfo, openedInfo)
}

func (p *receivedPut) remove() {
	_ = p.root.Remove(p.name)
	_ = p.root.Close()
}

func (s *Server) receivePut(w http.ResponseWriter, r *http.Request, rel string) (*receivedPut, bool) {
	tempPath, err := s.tempName(rel)
	if err != nil {
		http.Error(w, "create temporary name", http.StatusInternalServerError)
		return nil, false
	}
	tempRoot, err := s.root.OpenRoot(path.Dir(tempPath))
	if err != nil {
		s.writeFSError(w, err)
		return nil, false
	}
	temp := &receivedPut{path: tempPath, name: path.Base(tempPath), root: tempRoot}
	f, err := tempRoot.OpenFile(temp.name, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o600)
	if err != nil {
		temp.remove()
		s.writeFSError(w, err)
		return nil, false
	}
	hash := sha256.New()
	writeErr := writePutFile(f, io.TeeReader(http.MaxBytesReader(w, r.Body, maxPutSize), hash))
	if writeErr == nil {
		temp.etag = `"sha256-` + hex.EncodeToString(hash.Sum(nil)) + `"`
		return temp, true
	}
	temp.remove()
	var tooLarge *http.MaxBytesError
	if errors.As(writeErr, &tooLarge) {
		http.Error(w, "payload too large", http.StatusRequestEntityTooLarge)
	} else {
		http.Error(w, "write file", http.StatusInternalServerError)
	}
	return nil, false
}

func writePutFile(f recoveryFile, source io.Reader) error {
	_, writeErr := io.Copy(f, source)
	var syncErr error
	if writeErr == nil {
		syncErr = f.Sync()
	}
	closeErr := f.Close()
	return errors.Join(writeErr, syncErr, closeErr)
}

func (s *Server) preserveReplacementMode(source, destination string, exists bool) error {
	if !exists {
		return nil
	}
	info, err := s.root.Stat(destination)
	if err != nil {
		return err
	}
	if !info.Mode().IsRegular() {
		return errUnsafeFile
	}
	return s.root.Chmod(source, info.Mode().Perm())
}

func (s *Server) mkcol(w http.ResponseWriter, r *http.Request, rel string) {
	if rel == "." {
		http.Error(w, "collection exists", http.StatusMethodNotAllowed)
		return
	}
	if isRecoveryNamespace(rel) {
		http.Error(w, "cannot create recovery payload", http.StatusForbidden)
		return
	}
	if r.ContentLength != 0 {
		http.Error(w, "MKCOL body is unsupported", http.StatusUnsupportedMediaType)
		return
	}
	release, err := lockMutation(r.Context(), s.root)
	if err != nil {
		s.writeFSError(w, err)
		return
	}
	defer release()
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := s.recoverPendingBackups(r.Context(), rel); err != nil {
		s.writeFSError(w, err)
		return
	}
	if err := s.validateMutationPath(rel); err != nil {
		s.writeFSError(w, err)
		return
	}
	_, matches, err := s.resourcePrecondition(rel, r.Header.Get(headerIfMatch), r.Header.Get(headerIfNoneMatch))
	if err != nil {
		s.writeFSError(w, err)
		return
	}
	if !matches {
		http.Error(w, messagePrecondition, http.StatusPreconditionFailed)
		return
	}
	if r.Context().Err() != nil {
		return
	}
	if err := s.root.Mkdir(rel, 0o755); err != nil {
		if errors.Is(err, fs.ErrExist) {
			http.Error(w, "collection exists", http.StatusMethodNotAllowed)
			return
		}
		s.writeFSError(w, err)
		return
	}
	if err := s.syncParent(rel); err != nil {
		s.writeFSError(w, err)
		return
	}
	w.WriteHeader(http.StatusCreated)
}

func (s *Server) delete(w http.ResponseWriter, r *http.Request, rel string) {
	if rel == "." {
		http.Error(w, "cannot delete root", http.StatusForbidden)
		return
	}
	s.mu.RLock()
	if err := s.validateMutationPath(rel); err != nil && !errors.Is(err, fs.ErrNotExist) {
		s.mu.RUnlock()
		s.writeFSError(w, err)
		return
	}
	s.mu.RUnlock()
	parent := path.Dir(rel)
	if s.cleanupDeleteQuarantinesAt(r.Context(), parent) {
		defer s.queueCleanupParent(parent)
	}
	release, err := lockMutation(r.Context(), s.root)
	if err != nil {
		s.writeFSError(w, err)
		return
	}
	defer release()
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := s.recoverPendingBackups(r.Context(), rel); err != nil {
		s.writeFSError(w, err)
		return
	}
	if err := s.settleTrackedBackupBeforeRemoval(r.Context(), rel); err != nil {
		s.writeFSError(w, err)
		return
	}
	if err := s.validateMutationPath(rel); err != nil {
		s.writeFSError(w, err)
		return
	}
	if r.Context().Err() != nil {
		return
	}
	if err := s.removeTree(rel, r.Header.Get(headerIfMatch), r.Header.Get(headerIfNoneMatch)); errors.Is(err, errDeletePrecondition) {
		http.Error(w, messagePrecondition, http.StatusPreconditionFailed)
		return
	} else if err != nil {
		s.writeFSError(w, err)
		return
	}
	if isRecoveryPayload(rel) {
		cleanupRecoveryMetadata(rel, s.removeRecoveryMetadata)
	}
	if err := s.syncParent(rel); err != nil {
		s.writeFSError(w, err)
		return
	}
	w.WriteHeader(http.StatusNoContent)
}

func (s *Server) move(w http.ResponseWriter, r *http.Request, rel string) {
	if rel == "." {
		http.Error(w, "cannot move root", http.StatusForbidden)
		return
	}
	dst, err := s.destination(r.Header.Get("Destination"))
	if err != nil || dst == "." || s.isUnavailableDAVPath(dst) || isRecoveryNamespace(dst) {
		http.Error(w, "invalid destination", http.StatusBadRequest)
		return
	}
	overwrite := r.Header.Get("Overwrite")
	if overwrite != "" && overwrite != "T" && overwrite != "F" {
		http.Error(w, "invalid Overwrite", http.StatusBadRequest)
		return
	}
	release, err := lockMutation(r.Context(), s.root)
	if err != nil {
		s.writeFSError(w, err)
		return
	}
	defer release()
	s.mu.Lock()
	defer s.mu.Unlock()
	if err := s.recoverPendingBackups(r.Context(), rel); err != nil {
		s.writeFSError(w, err)
		return
	}
	if err := s.settleTrackedBackupBeforeRemoval(r.Context(), rel); err != nil {
		s.writeFSError(w, err)
		return
	}
	if dst != rel {
		if err := s.recoverPendingBackups(r.Context(), dst); err != nil {
			s.writeFSError(w, err)
			return
		}
	}
	if err := s.validateMutationPath(rel); err != nil {
		s.writeFSError(w, err)
		return
	}
	if err := s.validateMutationPath(dst); err != nil {
		s.writeFSError(w, err)
		return
	}
	info, etag, ok := s.moveSource(w, rel, r.Header.Get(headerIfMatch), r.Header.Get(headerIfNoneMatch))
	if !ok {
		return
	}
	dstInfo, dstExists, ok := s.moveDestination(w, dst, overwrite)
	if !ok {
		return
	}
	if dst != rel && dstExists && os.SameFile(info, dstInfo) {
		http.Error(w, "source and destination are the same resource", http.StatusForbidden)
		return
	}
	if dst == rel {
		w.WriteHeader(http.StatusNoContent)
		return
	}
	if r.Context().Err() != nil {
		return
	}
	if !dstExists && overwrite == "F" {
		err = renameNoReplace(s.root, rel, dst)
	} else {
		err = s.movePreservingMode(rel, dst, info, dstInfo, dstExists)
	}
	if errors.Is(err, fs.ErrExist) && overwrite == "F" {
		http.Error(w, messagePrecondition, http.StatusPreconditionFailed)
		return
	}
	if err != nil {
		s.writeFSError(w, err)
		return
	}
	if isRecoveryPayload(rel) {
		cleanupRecoveryMetadata(rel, s.removeRecoveryMetadata)
	}
	if err := syncMutationParents(s.syncParent, rel, dst); err != nil {
		s.writeFSError(w, err)
		return
	}
	if etag != "" {
		w.Header().Set("ETag", etag)
	}
	if dstExists {
		w.WriteHeader(http.StatusNoContent)
	} else {
		w.WriteHeader(http.StatusCreated)
	}
}

func (s *Server) moveSource(w http.ResponseWriter, rel, ifMatch, ifNoneMatch string) (fs.FileInfo, string, bool) {
	if err := s.validateMutationPath(rel); err != nil {
		s.writeFSError(w, err)
		return nil, "", false
	}
	info, err := s.root.Stat(rel)
	if err != nil {
		s.writeFSError(w, err)
		return nil, "", false
	}
	if !info.IsDir() && !info.Mode().IsRegular() {
		s.writeFSError(w, errUnsafeFile)
		return nil, "", false
	}
	etag := ""
	matches := matchesIfMatch(ifMatch, "", true) && matchesIfNoneMatch(ifNoneMatch, "", true)
	if info.Mode().IsRegular() {
		etag, matches, err = s.filePrecondition(rel, ifMatch, ifNoneMatch)
		if err != nil {
			http.Error(w, "hash file", http.StatusInternalServerError)
			return nil, "", false
		}
	}
	if !matches {
		http.Error(w, messagePrecondition, http.StatusPreconditionFailed)
		return nil, "", false
	}
	return info, etag, true
}

func (s *Server) moveDestination(w http.ResponseWriter, destination, overwrite string) (fs.FileInfo, bool, bool) {
	if err := s.validateMutationPath(destination); err != nil {
		s.writeFSError(w, err)
		return nil, false, false
	}
	info, err := s.root.Stat(destination)
	exists := err == nil
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		s.writeFSError(w, err)
		return nil, false, false
	}
	if exists && !info.IsDir() && !info.Mode().IsRegular() {
		s.writeFSError(w, errUnsafeFile)
		return nil, false, false
	}
	if exists && overwrite == "F" {
		http.Error(w, "destination exists", http.StatusPreconditionFailed)
		return nil, false, false
	}
	return info, exists, true
}

func (s *Server) movePreservingMode(source, destination string, sourceInfo, destinationInfo fs.FileInfo, exists bool) error {
	if err := s.validateMutationPath(source); err != nil {
		return err
	}
	if err := s.validateMutationPath(destination); err != nil {
		return err
	}
	return moveWithPreservedMode(source, destination, sourceInfo, destinationInfo, exists, s.root.Chmod, func() error {
		return s.moveReplace(source, destination, sourceInfo, destinationInfo, exists)
	})
}

func moveWithPreservedMode(source, destination string, sourceInfo, destinationInfo fs.FileInfo, exists bool, chmod func(string, fs.FileMode) error, move func() error) error {
	preserveMode := exists && sourceInfo.Mode().IsRegular() && destinationInfo.Mode().IsRegular()
	if preserveMode {
		if err := chmod(source, destinationInfo.Mode().Perm()); err != nil {
			return err
		}
	}
	err := move()
	if err == nil || !preserveMode {
		return err
	}
	return errors.Join(err, chmod(source, sourceInfo.Mode().Perm()))
}

func (s *Server) replace(source, destination string, exists bool) error {
	if !exists {
		return renameNoReplace(s.root, source, destination)
	}
	err := s.root.Rename(source, destination)
	if err == nil || !exists || runtime.GOOS != "windows" {
		return err
	}
	backup, backupErr := s.backupName(destination)
	if backupErr != nil {
		return err
	}
	return s.replaceUsingTrackedBackup(source, destination, backup, err)
}

func (s *Server) replaceLease(source, destination string, exists bool) error {
	if err := s.recoverLeaseBackupLocked(destination); err != nil {
		return err
	}
	err := s.root.Rename(source, destination)
	if err == nil || !exists || runtime.GOOS != "windows" {
		return err
	}
	backup := leaseBackupName(destination)
	return replaceUsingBackup(source, destination, backup, err, s.root.Rename, s.root.Remove)
}

func (s *Server) moveReplace(source, destination string, sourceInfo, destinationInfo fs.FileInfo, exists bool) error {
	err := s.root.Rename(source, destination)
	if err == nil || !exists || runtime.GOOS != "windows" {
		return err
	}
	if sourceInfo.IsDir() != destinationInfo.IsDir() || (destinationInfo.IsDir() && !s.emptyDir(destination)) {
		return err
	}
	backup, backupErr := s.backupName(destination)
	if backupErr != nil {
		return err
	}
	return s.replaceUsingTrackedBackup(source, destination, backup, err)
}

func (s *Server) replaceUsingTrackedBackup(source, destination, backup string, originalErr error) error {
	marker := backupMarkerName(backup)
	if err := s.createBackupMarker(marker, destination); err != nil {
		return errors.Join(originalErr, err)
	}
	cleanupMarker := func() {
		_ = s.root.Remove(marker)
		_ = s.syncParent(marker)
	}
	if err := s.root.Rename(destination, backup); err != nil {
		cleanupMarker()
		return originalErr
	}
	if err := s.syncParent(backup); err != nil {
		return errors.Join(err, s.restoreBackup(backup, destination, marker))
	}
	if err := s.root.Rename(source, destination); err != nil {
		return errors.Join(err, s.restoreBackup(backup, destination, marker))
	}
	if err := syncMutationParents(s.syncParent, source, destination); err != nil {
		return err
	}
	if err := s.root.RemoveAll(backup); err != nil {
		return nil
	}
	if err := s.syncParent(backup); err != nil {
		return nil
	}
	cleanupMarker()
	return nil
}

func (s *Server) restoreBackup(backup, destination, marker string) error {
	if err := renameNoReplace(s.root, backup, destination); err != nil {
		return fmt.Errorf("restore destination: %w", err)
	}
	if err := s.syncParent(destination); err != nil {
		return err
	}
	removeErr := s.root.Remove(marker)
	if removeErr == nil {
		removeErr = s.syncParent(marker)
	}
	return removeErr
}

func syncDistinctParent(syncParent func(string) error, source, destination string) error {
	if path.Dir(source) == path.Dir(destination) {
		return nil
	}
	return syncParent(source)
}

func syncMutationParents(syncParent func(string) error, source, destination string) error {
	return errors.Join(syncParent(destination), syncDistinctParent(syncParent, source, destination))
}

func replaceUsingBackup(source, destination, backup string, originalErr error, rename func(string, string) error, remove func(string) error) error {
	if err := rename(destination, backup); err != nil {
		return originalErr
	}
	if err := rename(source, destination); err != nil {
		if restoreErr := rename(backup, destination); restoreErr != nil {
			return fmt.Errorf("%w (restore destination: %v)", err, restoreErr)
		}
		return err
	}
	_ = remove(backup)
	return nil
}

func (s *Server) emptyDir(name string) bool {
	dir, err := s.root.Open(name)
	if err != nil {
		return false
	}
	defer dir.Close()
	_, err = dir.ReadDir(1)
	return errors.Is(err, io.EOF)
}

func (s *Server) destination(raw string) (string, error) {
	u, err := url.Parse(raw)
	if err != nil || u.Scheme != "http" || u.Host != s.host || u.RawQuery != "" || u.Fragment != "" || u.User != nil {
		return "", errors.New("invalid destination")
	}
	if !strings.HasPrefix(u.Path, s.base) {
		return "", errors.New("destination outside launcher")
	}
	return requestPath(strings.TrimPrefix(u.Path, s.base))
}

func (s *Server) etag(rel string) (string, bool, error) {
	if rel == "." {
		return "", false, nil
	}
	f, _, err := s.openRegular(rel)
	if errors.Is(err, fs.ErrNotExist) {
		return "", false, nil
	}
	if err != nil {
		return "", false, err
	}
	defer f.Close()
	etag, err := fileETag(f)
	return etag, true, err
}

func (s *Server) etagValue(rel string) (string, error) {
	etag, exists, err := s.etag(rel)
	if err != nil || !exists {
		if err == nil {
			err = fs.ErrNotExist
		}
		return "", err
	}
	return etag, nil
}

func (s *Server) resourcePrecondition(rel, ifMatch, ifNoneMatch string) (bool, bool, error) {
	info, err := s.root.Stat(rel)
	if errors.Is(err, fs.ErrNotExist) {
		return false, matchesIfMatch(ifMatch, "", false) && matchesIfNoneMatch(ifNoneMatch, "", false), nil
	}
	if err != nil {
		return false, false, err
	}
	if !info.IsDir() && !info.Mode().IsRegular() {
		return false, false, errUnsafeFile
	}
	if info.Mode().IsRegular() {
		_, matches, err := s.filePrecondition(rel, ifMatch, ifNoneMatch)
		return true, matches, err
	}
	return true, matchesIfMatch(ifMatch, "", true) && matchesIfNoneMatch(ifNoneMatch, "", true), nil
}

func (s *Server) filePrecondition(rel, ifMatch, ifNoneMatch string) (string, bool, error) {
	return evaluateFilePrecondition(ifMatch, ifNoneMatch, func() (string, error) {
		return s.etagValue(rel)
	})
}

func evaluateFilePrecondition(ifMatch, ifNoneMatch string, current func() (string, error)) (string, bool, error) {
	if hasETagWildcard(ifNoneMatch) {
		return "", false, nil
	}
	needsETag := ifNoneMatch != "" || (ifMatch != "" && !hasETagWildcard(ifMatch))
	if !needsETag {
		return "", true, nil
	}
	etag, err := current()
	if err != nil {
		return "", false, err
	}
	return etag, matchesIfMatch(ifMatch, etag, true) && matchesIfNoneMatch(ifNoneMatch, etag, true), nil
}

func hasETagWildcard(header string) bool {
	return anyETag(header, func(value string) bool { return value == "*" })
}

func matchesIfMatch(header, current string, exists bool) bool {
	if header == "" {
		return true
	}
	return anyETag(header, func(value string) bool {
		if value == "*" {
			return exists
		}
		return exists && !strings.HasPrefix(value, "W/") && !strings.HasPrefix(current, "W/") && value == current
	})
}

func matchesIfNoneMatch(header, current string, exists bool) bool {
	if header == "" {
		return true
	}
	return !anyETag(header, func(value string) bool {
		if value == "*" {
			return exists
		}
		return exists && weakETag(value) == weakETag(current)
	})
}

func anyETag(header string, match func(string) bool) bool {
	for {
		header = strings.TrimLeft(header, " \t")
		if header == "" {
			return false
		}
		if header[0] == ',' {
			header = header[1:]
			continue
		}
		if header[0] == '*' {
			rest := strings.TrimLeft(header[1:], " \t")
			if rest != "" && rest[0] != ',' {
				return false
			}
			return match("*")
		}
		start := 0
		if strings.HasPrefix(header, "W/") {
			start = 2
		}
		if len(header) < start+2 || header[start] != '"' {
			return false
		}
		end := start + 1
		for ; end < len(header) && header[end] != '"'; end++ {
			c := header[end]
			if c != 0x21 && !(c >= 0x23 && c <= 0x7e) && c < 0x80 {
				return false
			}
		}
		if end == len(header) {
			return false
		}
		rest := strings.TrimLeft(header[end+1:], " \t")
		if rest != "" && rest[0] != ',' {
			return false
		}
		if match(header[:end+1]) {
			return true
		}
		header = rest
	}
}

func weakETag(value string) string {
	return strings.TrimPrefix(value, "W/")
}
