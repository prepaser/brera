package launcher

import (
	"bytes"
	"context"
	"encoding/xml"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"net/http"
	"net/url"
	"os"
	"path"
	"path/filepath"
	"strings"
)

func (s *Server) serveDAV(w http.ResponseWriter, r *http.Request, rel string) {
	switch r.Method {
	case http.MethodGet, http.MethodHead:
		s.serveFile(w, r, rel)
	case methodPropfind:
		s.propfind(w, r, rel)
	case http.MethodPut:
		s.put(w, r, rel)
	case methodMkcol:
		s.mkcol(w, r, rel)
	case http.MethodDelete:
		s.delete(w, r, rel)
	case methodMove:
		s.move(w, r, rel)
	default:
		w.Header().Set("Allow", davMethods)
		http.Error(w, messageMethodNotAllowed, http.StatusMethodNotAllowed)
	}
}

func (s *Server) propfind(w http.ResponseWriter, r *http.Request, rel string) {
	depth := r.Header.Get("Depth")
	if depth != "0" && depth != "1" {
		http.Error(w, "Depth must be 0 or 1", http.StatusBadRequest)
		return
	}
	info, err := s.propfindInfo(r.Context(), rel)
	if errors.Is(err, fs.ErrNotExist) {
		if err = s.recoverReadBackups(r.Context(), rel, false); err == nil {
			info, err = s.propfindInfo(r.Context(), rel)
		}
	}
	if err != nil {
		s.writeFSError(w, err)
		return
	}
	entries := []davEntry{{name: rel, info: info}}
	if depth == "1" && info.IsDir() {
		children, err := s.propfindChildren(r.Context(), rel, info)
		if errors.Is(err, errDAVResponseTooLarge) {
			writeDAVListingTooLarge(w)
			return
		}
		if errors.Is(err, errReadDirectory) {
			http.Error(w, "read directory", http.StatusInternalServerError)
			return
		}
		if err != nil {
			s.writeFSError(w, err)
			return
		}
		entries = append(entries, children...)
	}
	response, err := s.encodeDAVResponse(entries)
	if err != nil {
		writeDAVListingTooLarge(w)
		return
	}
	w.Header().Set(headerContentType, "application/xml; charset=utf-8")
	w.WriteHeader(http.StatusMultiStatus)
	_, _ = w.Write(response)
}

func writeDAVListingTooLarge(w http.ResponseWriter) {
	w.Header().Set("X-Brera-Error", "directory-listing-too-large")
	http.Error(w, "directory listing too large", http.StatusInsufficientStorage)
}

func (s *Server) propfindInfo(ctx context.Context, rel string) (fs.FileInfo, error) {
	return s.propfindInfoWithAliases(ctx, rel, nil)
}

func (s *Server) propfindInfoWithAliases(ctx context.Context, rel string, aliases *privateAliasListing) (fs.FileInfo, error) {
	linkedDirectory, err := s.hasSymlinkDirectory(rel)
	if err != nil {
		return nil, err
	}
	if linkedDirectory {
		return nil, errSymlinkDirectory
	}
	info, err := s.publicInfo(rel)
	if err != nil {
		return nil, err
	}
	if !info.IsDir() && !info.Mode().IsRegular() {
		return nil, errUnsafeFile
	}
	if info.Mode().IsRegular() {
		file, openedInfo, err := s.openPublicRegularWithAliases(ctx, rel, aliases)
		if err != nil {
			return nil, err
		}
		file.Close()
		return openedInfo, nil
	}
	return info, nil
}

func (s *Server) propfindChildren(ctx context.Context, rel string, expected fs.FileInfo) ([]davEntry, error) {
	return s.listDAVChildren(ctx, rel, expected, true)
}

func (s *Server) listDAVChildren(ctx context.Context, rel string, expected fs.FileInfo, checkBackups bool) ([]davEntry, error) {
	directory, err := s.root.OpenRoot(rel)
	if err != nil {
		return nil, err
	}
	defer directory.Close()
	dir, err := directory.Open(".")
	if err != nil {
		return nil, err
	}
	defer dir.Close()
	directoryInfo, err := dir.Stat()
	if err != nil {
		return nil, err
	}
	currentInfo, err := s.propfindInfo(ctx, rel)
	if err != nil {
		return nil, err
	}
	if !os.SameFile(expected, directoryInfo) || !os.SameFile(directoryInfo, currentInfo) {
		return nil, errSnapshotChanged
	}
	reserved := make([]fs.FileInfo, len(s.reservedNames))
	for i, name := range s.reservedNames {
		reserved[i], _ = s.root.Stat(name)
	}
	limit := s.davEntriesLimit()
	entries := make([]davEntry, 0, min(limit, davReadBatchSize))
	aliases := &privateAliasListing{server: s}
	scanned := 0
	for {
		if err := ctx.Err(); err != nil {
			return nil, err
		}
		children, readErr := dir.ReadDir(davReadBatchSize)
		for _, child := range children {
			scanned++
			if scanned > limit {
				return nil, errDAVResponseTooLarge
			}
			if checkBackups && isBackupMarkerName(child.Name()) {
				if err := s.recoverReadBackups(ctx, rel, true); err != nil {
					return nil, err
				}
				return s.listDAVChildren(ctx, rel, expected, false)
			}
			childPath := path.Join(rel, child.Name())
			entry, ok, err := s.propfindDirectoryChild(ctx, directory, childPath, child.Name(), reserved, aliases)
			if err != nil {
				return nil, err
			}
			if ok {
				entries = append(entries, entry)
			}
		}
		if errors.Is(readErr, io.EOF) {
			break
		}
		if readErr != nil {
			return nil, fmt.Errorf("%w: %v", errReadDirectory, readErr)
		}
	}
	currentInfo, err = s.propfindInfo(ctx, rel)
	if err != nil || !os.SameFile(directoryInfo, currentInfo) {
		if err != nil {
			return nil, err
		}
		return nil, errSnapshotChanged
	}
	for i, name := range s.reservedNames {
		current, err := s.root.Stat(name)
		if (reserved[i] == nil) != (err != nil) || err == nil && !os.SameFile(reserved[i], current) {
			return nil, errSnapshotChanged
		}
	}
	if aliases.ready {
		ctx, cancel := context.WithTimeout(ctx, privateAliasScanTimeout)
		defer cancel()
		s.mu.RLock()
		defer s.mu.RUnlock()
		if err := aliases.validate(ctx); err != nil {
			return nil, err
		}
		filtered := entries[:0]
		for _, entry := range entries {
			if entry.info.Mode().IsRegular() {
				private, err := aliases.matches(ctx, entry.info)
				if err != nil {
					return nil, err
				}
				if private {
					continue
				}
			}
			filtered = append(filtered, entry)
		}
		entries = filtered
	}
	return entries, nil
}

func (s *Server) propfindDirectoryChild(ctx context.Context, directory *os.Root, childPath, name string, reserved []fs.FileInfo, aliases *privateAliasListing) (davEntry, bool, error) {
	if err := ctx.Err(); err != nil {
		return davEntry{}, false, err
	}
	if isPrivatePath(childPath) {
		return davEntry{}, false, nil
	}
	if !strings.Contains(childPath, "/") {
		for _, reservedName := range s.reservedNames {
			if strings.EqualFold(name, reservedName) {
				return davEntry{}, false, nil
			}
		}
	}
	info, err := directory.Lstat(name)
	if err != nil {
		if errors.Is(err, fs.ErrNotExist) {
			return davEntry{}, false, fmt.Errorf("%w: %v", errReadDirectory, err)
		}
		return davEntry{}, false, err
	}
	if info.Mode()&os.ModeSymlink != 0 {
		return s.propfindChildWithAliases(ctx, childPath, aliases)
	}
	for _, entry := range reserved {
		if entry != nil && os.SameFile(entry, info) {
			return davEntry{}, false, nil
		}
	}
	if info.IsDir() {
		current, err := directory.Lstat(name)
		if err != nil {
			return davEntry{}, false, err
		}
		if current.Mode()&os.ModeSymlink != 0 || !os.SameFile(info, current) {
			return davEntry{}, false, errSnapshotChanged
		}
		return davEntry{name: childPath, info: info}, true, nil
	}
	if !info.Mode().IsRegular() {
		return davEntry{}, false, nil
	}
	file, err := openRegularCandidate(directory, name)
	if err != nil {
		if errors.Is(err, fs.ErrNotExist) {
			return davEntry{}, false, fmt.Errorf("%w: %v", errReadDirectory, err)
		}
		return davEntry{}, false, err
	}
	defer file.Close()
	opened, err := file.Stat()
	if err != nil {
		return davEntry{}, false, err
	}
	current, err := directory.Lstat(name)
	if err != nil {
		return davEntry{}, false, err
	}
	if !opened.Mode().IsRegular() || current.Mode()&os.ModeSymlink != 0 || !os.SameFile(info, opened) || !os.SameFile(opened, current) {
		return davEntry{}, false, errSnapshotChanged
	}
	links, err := regularFileLinkCount(file, opened)
	if err != nil {
		return davEntry{}, false, err
	}
	if links > 1 {
		private, err := s.privateFileIdentity(ctx, opened, aliases)
		if err != nil || private {
			return davEntry{}, false, err
		}
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
	current, err = directory.Lstat(name)
	if err != nil {
		return davEntry{}, false, err
	}
	latest, err := file.Stat()
	if err != nil {
		return davEntry{}, false, err
	}
	if current.Mode()&os.ModeSymlink != 0 || !os.SameFile(opened, current) || !os.SameFile(opened, latest) {
		return davEntry{}, false, errSnapshotChanged
	}
	latestLinks, err := regularFileLinkCount(file, latest)
	if err != nil {
		return davEntry{}, false, err
	}
	if latestLinks != links && latestLinks > 1 {
		private, err := s.privateFileIdentity(ctx, latest, aliases)
		if err != nil || private {
			return davEntry{}, false, err
		}
	}
	return davEntry{name: childPath, info: opened}, true, nil
}

func (s *Server) davEntriesLimit() int {
	if s.davEntryLimit > 0 {
		return s.davEntryLimit
	}
	return maxDAVEntries
}

func (s *Server) davResponseBytesLimit() int {
	if s.davResponseLimit > 0 {
		return s.davResponseLimit
	}
	return maxDAVResponseSize
}

func (s *Server) encodeDAVResponse(entries []davEntry) ([]byte, error) {
	w := &davLimitWriter{remaining: s.davResponseBytesLimit()}
	if _, err := io.WriteString(w, `<?xml version="1.0" encoding="utf-8"?><D:multistatus xmlns:D="DAV:">`); err != nil {
		return nil, err
	}
	for _, entry := range entries {
		if err := writeDAVEntry(w, s.href(entry.name, entry.info.IsDir()), entry.info); err != nil {
			return nil, err
		}
	}
	if _, err := io.WriteString(w, `</D:multistatus>`); err != nil {
		return nil, err
	}
	return w.Bytes(), nil
}

type davLimitWriter struct {
	buffer    bytes.Buffer
	remaining int
}

func (w *davLimitWriter) Write(data []byte) (int, error) {
	if len(data) > w.remaining {
		return 0, errDAVResponseTooLarge
	}
	w.remaining -= len(data)
	return w.buffer.Write(data)
}

func (w *davLimitWriter) Bytes() []byte { return w.buffer.Bytes() }

func (s *Server) propfindChildWithAliases(ctx context.Context, childPath string, aliases *privateAliasListing) (davEntry, bool, error) {
	if s.isReserved(childPath) || isPrivatePath(childPath) {
		return davEntry{}, false, nil
	}
	info, err := s.propfindInfoWithAliases(ctx, childPath, aliases)
	if err != nil {
		switch {
		case errors.Is(err, errUnsafeFile), errors.Is(err, errPrivateAlias),
			errors.Is(err, errReserved), errors.Is(err, errSymlinkDirectory):
			return davEntry{}, false, nil
		case errors.Is(err, fs.ErrNotExist):
			if link, linkErr := s.root.Lstat(childPath); linkErr == nil && link.Mode()&os.ModeSymlink != 0 {
				return davEntry{}, false, nil
			}
			return davEntry{}, false, fmt.Errorf("%w: %v", errReadDirectory, err)
		default:
			return davEntry{}, false, err
		}
	}
	return davEntry{name: childPath, info: info}, true, nil
}

func (s *Server) hasSymlinkDirectory(rel string) (bool, error) {
	if rel == "." {
		return false, nil
	}
	current := ""
	for _, part := range strings.Split(rel, "/") {
		if current == "" {
			current = part
		} else {
			current += "/" + part
		}
		linkInfo, err := s.root.Lstat(current)
		if err != nil {
			return false, err
		}
		if linkInfo.Mode()&os.ModeSymlink == 0 {
			continue
		}
		if _, err := s.resolvePublicPath(current); err != nil {
			return false, err
		}
		info, err := s.root.Stat(current)
		if err != nil {
			return false, err
		}
		if info.IsDir() {
			return true, nil
		}
	}
	return false, nil
}

func (s *Server) hasSymlinkComponent(rel string) (bool, error) {
	if rel == "." {
		return false, nil
	}
	current := ""
	for _, part := range strings.Split(rel, "/") {
		if current == "" {
			current = part
		} else {
			current += "/" + part
		}
		info, err := s.root.Lstat(current)
		if err != nil {
			return false, err
		}
		if info.Mode()&os.ModeSymlink != 0 {
			return true, nil
		}
	}
	return false, nil
}

func (s *Server) publicInfo(rel string) (fs.FileInfo, error) {
	resolved, err := s.resolvePublicPath(rel)
	if err != nil {
		return nil, err
	}
	info, err := s.root.Stat(resolved)
	if err != nil {
		return nil, err
	}
	current, err := s.resolvePublicPath(rel)
	if err != nil {
		return nil, err
	}
	currentInfo, err := s.root.Lstat(current)
	if err != nil {
		return nil, err
	}
	if current != resolved || currentInfo.Mode()&os.ModeSymlink != 0 || !os.SameFile(info, currentInfo) {
		return nil, errSnapshotChanged
	}
	return info, nil
}

func (s *Server) resolvePublicPath(rel string) (string, error) {
	resolved := rel
	followedSymlink := false
	for hops := 0; hops < 64; hops++ {
		parts := strings.Split(resolved, "/")
		current := ""
		followed := false
		for index, part := range parts {
			if current == "" {
				current = part
			} else {
				current += "/" + part
			}
			info, err := s.root.Lstat(current)
			if err != nil {
				return "", err
			}
			if info.Mode()&os.ModeSymlink == 0 {
				continue
			}
			target, err := s.root.Readlink(current)
			if err != nil {
				return "", err
			}
			var ok bool
			resolved, ok = resolveSymlinkTarget(path.Dir(current), target)
			if !ok {
				return "", errUnsafeFile
			}
			if index+1 < len(parts) {
				resolved = path.Join(resolved, strings.Join(parts[index+1:], "/"))
			}
			followed = true
			followedSymlink = true
			break
		}
		if followed {
			continue
		}
		if followedSymlink && s.isUnavailableDAVPath(resolved) {
			return "", errReserved
		}
		return resolved, nil
	}
	return "", errUnsafeFile
}

func resolveSymlinkTarget(parent, target string) (string, bool) {
	if filepath.IsAbs(target) || filepath.VolumeName(target) != "" {
		return "", false
	}
	resolved := filepath.ToSlash(filepath.Clean(filepath.Join(filepath.FromSlash(parent), target)))
	if resolved == "." {
		return resolved, true
	}
	if resolved == ".." || strings.HasPrefix(resolved, "../") {
		return "", false
	}
	return resolved, true
}

type davEntry struct {
	name string
	info fs.FileInfo
}

func (s *Server) href(rel string, directory bool) string {
	if rel == "." {
		return s.base
	}
	encoded := make([]string, 0, strings.Count(rel, "/")+1)
	for _, part := range strings.Split(rel, "/") {
		encoded = append(encoded, url.PathEscape(part))
	}
	href := s.base + strings.Join(encoded, "/")
	if directory {
		href += "/"
	}
	return href
}

func writeDAVEntry(w io.Writer, href string, info fs.FileInfo) error {
	if _, err := io.WriteString(w, `<D:response><D:href>`+xmlEscape(href)+`</D:href><D:propstat><D:prop>`); err != nil {
		return err
	}
	if info.IsDir() {
		if _, err := io.WriteString(w, `<D:resourcetype><D:collection/></D:resourcetype>`); err != nil {
			return err
		}
	} else {
		if _, err := io.WriteString(w, `<D:resourcetype/><D:getcontentlength>`+fmt.Sprint(info.Size())+`</D:getcontentlength>`); err != nil {
			return err
		}
	}
	_, err := io.WriteString(w, `<D:getlastmodified>`+info.ModTime().UTC().Format(http.TimeFormat)+`</D:getlastmodified></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>`)
	return err
}

func xmlEscape(value string) string {
	var b strings.Builder
	_ = xml.EscapeText(&b, []byte(value))
	return b.String()
}

func (s *Server) writeFSError(w http.ResponseWriter, err error) {
	switch {
	case errors.Is(err, errBackupVerification):
		http.Error(w, "backup recovery verification unavailable", http.StatusServiceUnavailable)
	case errors.Is(err, fs.ErrNotExist):
		http.Error(w, "not found", http.StatusNotFound)
	case errors.Is(err, fs.ErrExist):
		http.Error(w, "already exists", http.StatusConflict)
	case errors.Is(err, errUnsafeFile):
		http.Error(w, "unsafe file type", http.StatusForbidden)
	case errors.Is(err, errPrivateAlias):
		http.Error(w, "private artifact alias", http.StatusForbidden)
	case errors.Is(err, errPrivateAliasVerification):
		http.Error(w, "private alias verification unavailable", http.StatusServiceUnavailable)
	case errors.Is(err, context.DeadlineExceeded):
		http.Error(w, "private alias verification timed out", http.StatusServiceUnavailable)
	case errors.Is(err, errSymlinkDirectory):
		http.Error(w, "symlink directory", http.StatusForbidden)
	case errors.Is(err, errReserved):
		http.Error(w, "not found", http.StatusNotFound)
	case errors.Is(err, fs.ErrPermission), errors.Is(err, fs.ErrInvalid):
		http.Error(w, "forbidden", http.StatusForbidden)
	default:
		http.Error(w, "filesystem error", http.StatusConflict)
	}
}
