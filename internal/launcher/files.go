package launcher

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"io"
	"io/fs"
	"net/http"
	"os"
	"path"
	"strconv"
	"strings"
	"time"
)

const maxConditionalRangeCapture = 64 << 10
const maxSnapshotWitnesses = 128
const snapshotWitnessBytes = 512

type snapshotWitness struct {
	size    int64
	offsets [3]int64
	samples [3][]byte
}

func (s *Server) serveFile(w http.ResponseWriter, r *http.Request, rel string) {
	s.mu.RLock()
	f, info, err := s.openRegular(rel)
	s.mu.RUnlock()
	if errors.Is(err, fs.ErrNotExist) {
		if err = s.recoverReadBackups(r.Context(), rel, false); err == nil {
			s.mu.RLock()
			f, info, err = s.openRegular(rel)
			s.mu.RUnlock()
		}
	}
	if err != nil {
		s.writeFSError(w, err)
		return
	}
	if info.Size() < 0 || info.Size() > maxPutSize {
		f.Close()
		http.Error(w, "file too large", http.StatusRequestEntityTooLarge)
		return
	}
	links, err := regularFileLinkCount(f, info)
	if err != nil {
		f.Close()
		s.writeFSError(w, err)
		return
	}
	if links > 1 {
		private, err := s.hasPrivateFileIdentity(r.Context(), info)
		if err != nil {
			f.Close()
			s.writeFSError(w, err)
			return
		}
		if private {
			f.Close()
			s.writeFSError(w, errPrivateAlias)
			return
		}
	}
	s.mu.RLock()
	if !s.currentRegularFile(rel, f, info) {
		s.mu.RUnlock()
		f.Close()
		http.Error(w, "file changed while reading", http.StatusConflict)
		return
	}
	currentInfo, statErr := f.Stat()
	if statErr != nil {
		s.mu.RUnlock()
		f.Close()
		s.writeFSError(w, statErr)
		return
	}
	currentLinks, linkErr := regularFileLinkCount(f, currentInfo)
	if linkErr != nil {
		s.mu.RUnlock()
		f.Close()
		s.writeFSError(w, linkErr)
		return
	}
	if currentLinks != links && currentLinks > 1 {
		private, aliasErr := s.hasPrivateFileIdentity(r.Context(), currentInfo)
		if aliasErr != nil {
			s.mu.RUnlock()
			f.Close()
			s.writeFSError(w, aliasErr)
			return
		}
		if private {
			s.mu.RUnlock()
			f.Close()
			s.writeFSError(w, errPrivateAlias)
			return
		}
	}
	if currentInfo.Size() != info.Size() {
		f.Close()
		s.mu.RUnlock()
		http.Error(w, "file changed while reading", http.StatusConflict)
		return
	}
	s.mu.RUnlock()
	releaseGuard := acquireSnapshotGuard(f)
	closeGuard := func() {
		if releaseGuard != nil {
			releaseGuard()
			releaseGuard = nil
		}
	}
	defer closeGuard()
	reader := snapshotReader{context: r.Context(), source: f}
	start, length, partial := singleSnapshotRange(r, info.Size())
	conditional := r.Header.Get("If-Match") != "" || r.Header.Get("If-Unmodified-Since") != "" ||
		r.Header.Get("If-None-Match") != "" || r.Header.Get("If-Modified-Since") != ""
	if conditional && r.Method == http.MethodGet && r.Header.Get("Range") == "" &&
		r.Header.Get("If-Match") == "" && r.Header.Get("If-Unmodified-Since") == "" &&
		s.snapshotWitnessChanged(r.Context(), f, currentInfo.Size(), r.Header.Get("If-None-Match")) {
		conditional = false
	}
	if r.Method == http.MethodHead || conditional {
		reserved := min(info.Size(), 512)
		captureLength := int64(0)
		if partial && length <= maxConditionalRangeCapture && start+length > reserved && s.reserveSnapshot(reserved+length) {
			reserved += length
			captureLength = length
		} else if !s.reserveSnapshot(reserved) {
			closeGuard()
			f.Close()
			http.Error(w, "snapshot capacity exhausted", http.StatusServiceUnavailable)
			return
		}
		snapshot, etag, err := snapshotWindowFile(reader, info.Size(), start, captureLength)
		if err == nil {
			err = verifyCapturedRevision(f, currentInfo, etag, releaseGuard != nil)
		}
		if err != nil {
			s.releaseSnapshot(reserved)
			closeGuard()
			f.Close()
			if errors.Is(err, errSnapshotChanged) {
				http.Error(w, "file changed while reading", http.StatusConflict)
			} else {
				http.Error(w, "read file", http.StatusInternalServerError)
			}
			return
		}
		status := filePreconditionStatus(r, path.Base(rel), currentInfo.ModTime(), etag, snapshot)
		if r.Method == http.MethodHead || status == http.StatusNotModified || status == http.StatusPreconditionFailed ||
			partial && (captureLength > 0 || start+length <= int64(len(snapshot.prefix))) {
			closeGuard()
			f.Close()
			defer s.releaseSnapshot(reserved)
			w.Header().Set("ETag", etag)
			http.ServeContent(w, r, path.Base(rel), currentInfo.ModTime(), snapshot)
			return
		}
		s.releaseSnapshot(reserved)
		if _, err := f.Seek(0, io.SeekStart); err != nil {
			closeGuard()
			f.Close()
			http.Error(w, "read file", http.StatusInternalServerError)
			return
		}
	}
	if partial {
		captureLength := length
		if start+length <= min(info.Size(), 512) {
			captureLength = 0
		}
		reserved := min(info.Size(), 512) + captureLength
		if !s.reserveSnapshot(reserved) {
			closeGuard()
			f.Close()
			http.Error(w, "snapshot capacity exhausted", http.StatusServiceUnavailable)
			return
		}
		snapshot, etag, err := snapshotWindowFile(reader, info.Size(), start, captureLength)
		if err == nil {
			err = verifyCapturedRevision(f, currentInfo, etag, releaseGuard != nil)
		}
		if err != nil {
			s.releaseSnapshot(reserved)
			closeGuard()
			f.Close()
			if errors.Is(err, errSnapshotChanged) {
				http.Error(w, "file changed while reading", http.StatusConflict)
			} else {
				http.Error(w, "read file", http.StatusInternalServerError)
			}
			return
		}
		closeGuard()
		f.Close()
		defer s.releaseSnapshot(reserved)
		w.Header().Set("ETag", etag)
		http.ServeContent(w, r, path.Base(rel), currentInfo.ModTime(), snapshot)
		return
	}
	if !s.reserveSnapshot(info.Size()) {
		closeGuard()
		f.Close()
		http.Error(w, "snapshot capacity exhausted", http.StatusServiceUnavailable)
		return
	}
	snapshotter := s.snapshotFile
	if snapshotter == nil {
		snapshotter = snapshotFile
	}
	snapshot, etag, err := snapshotter(reader, info.Size())
	if err == nil {
		err = verifyCapturedRevision(f, currentInfo, etag, releaseGuard != nil)
	}
	closeGuard()
	f.Close()
	if err != nil {
		s.releaseSnapshot(info.Size())
		if errors.Is(err, errSnapshotChanged) {
			http.Error(w, "file changed while reading", http.StatusConflict)
			return
		}
		if errors.Is(err, errSnapshotTooLarge) {
			http.Error(w, "file too large", http.StatusRequestEntityTooLarge)
			return
		}
		http.Error(w, "read file", http.StatusInternalServerError)
		return
	}
	defer s.releaseSnapshot(info.Size())
	s.rememberSnapshotWitness(etag, info.Size(), snapshot)
	w.Header().Set("ETag", etag)
	http.ServeContent(w, r, path.Base(rel), currentInfo.ModTime(), snapshot)
}

func (s *Server) snapshotWitnessChanged(ctx context.Context, file *os.File, size int64, etag string) bool {
	s.snapshotMu.Lock()
	witness, ok := s.snapshotWitnesses[strings.TrimPrefix(etag, "W/")]
	s.snapshotMu.Unlock()
	if !ok {
		return false
	}
	if size != witness.size {
		return true
	}
	var sample [snapshotWitnessBytes]byte
	for i, previous := range witness.samples {
		if len(previous) == 0 {
			continue
		}
		if ctx.Err() != nil {
			return false
		}
		if n, err := file.ReadAt(sample[:len(previous)], witness.offsets[i]); err != nil || n != len(previous) {
			return false
		}
		if !bytes.Equal(previous, sample[:len(previous)]) {
			return true
		}
	}
	return false
}

func (s *Server) rememberSnapshotWitness(etag string, size int64, snapshot *bytes.Reader) {
	witness := snapshotWitness{size: size}
	witness.offsets = [3]int64{0, max(0, size/2-snapshotWitnessBytes/2), max(0, size-snapshotWitnessBytes)}
	for i, offset := range witness.offsets {
		length := min(size-offset, snapshotWitnessBytes)
		witness.samples[i] = make([]byte, length)
		if length > 0 {
			if _, err := snapshot.ReadAt(witness.samples[i], offset); err != nil {
				return
			}
		}
	}
	s.snapshotMu.Lock()
	defer s.snapshotMu.Unlock()
	if s.snapshotWitnesses == nil {
		s.snapshotWitnesses = make(map[string]snapshotWitness)
	}
	if _, exists := s.snapshotWitnesses[etag]; !exists && len(s.snapshotWitnesses) >= maxSnapshotWitnesses {
		for oldest := range s.snapshotWitnesses {
			delete(s.snapshotWitnesses, oldest)
			break
		}
	}
	s.snapshotWitnesses[etag] = witness
}

func (s *Server) currentRegularFile(rel string, f *os.File, opened fs.FileInfo) bool {
	current, err := s.resolvePublicPath(rel)
	if err != nil {
		return false
	}
	currentInfo, err := s.root.Lstat(current)
	if err != nil || currentInfo.Mode()&os.ModeSymlink != 0 || !currentInfo.Mode().IsRegular() {
		return false
	}
	stat, err := f.Stat()
	return err == nil && os.SameFile(opened, currentInfo) && os.SameFile(stat, currentInfo)
}

func (s *Server) reserveSnapshot(size int64) bool {
	if size < 0 || size > maxPutSize {
		return false
	}
	s.snapshotMu.Lock()
	defer s.snapshotMu.Unlock()
	if s.snapshotUsed > maxSnapshotMemory-size {
		return false
	}
	s.snapshotUsed += size
	return true
}

func (s *Server) releaseSnapshot(size int64) {
	s.snapshotMu.Lock()
	s.snapshotUsed -= size
	s.snapshotMu.Unlock()
}

type snapshotReader struct {
	context context.Context
	source  io.Reader
}

func (r snapshotReader) Read(p []byte) (int, error) {
	if err := r.context.Err(); err != nil {
		return 0, err
	}
	return r.source.Read(p[:min(len(p), 64<<10)])
}

func snapshotFile(source io.Reader, size int64) (*bytes.Reader, string, error) {
	if size < 0 || size > maxPutSize {
		return nil, "", errSnapshotTooLarge
	}
	data := make([]byte, int(size))
	if _, err := io.ReadFull(source, data); err != nil {
		if errors.Is(err, io.EOF) || errors.Is(err, io.ErrUnexpectedEOF) {
			return nil, "", errSnapshotChanged
		}
		return nil, "", err
	}
	var extra [1]byte
	if _, err := io.ReadFull(source, extra[:]); err == nil {
		return nil, "", errSnapshotChanged
	} else if !errors.Is(err, io.EOF) {
		return nil, "", err
	}
	h := sha256.Sum256(data)
	return bytes.NewReader(data), `"sha256-` + hex.EncodeToString(h[:]) + `"`, nil
}

func singleSnapshotRange(r *http.Request, size int64) (int64, int64, bool) {
	if r.Method != http.MethodGet || r.Header.Get("If-Range") != "" || size <= 512 {
		return 0, 0, false
	}
	raw := r.Header.Get("Range")
	if !strings.HasPrefix(raw, "bytes=") || strings.Contains(raw, ",") {
		return 0, 0, false
	}
	first, last, ok := strings.Cut(strings.TrimSpace(strings.TrimPrefix(raw, "bytes=")), "-")
	if !ok {
		return 0, 0, false
	}
	first, last = strings.TrimSpace(first), strings.TrimSpace(last)
	var start, end int64
	if first == "" {
		count, err := strconv.ParseInt(last, 10, 64)
		if err != nil || count <= 0 {
			return 0, 0, false
		}
		start = size - min(count, size)
		end = size - 1
	} else {
		var err error
		start, err = strconv.ParseInt(first, 10, 64)
		if err != nil || start < 0 || start >= size {
			return 0, 0, false
		}
		end = size - 1
		if last != "" {
			end, err = strconv.ParseInt(last, 10, 64)
			if err != nil || end < start {
				return 0, 0, false
			}
			end = min(end, size-1)
		}
	}
	length := end - start + 1
	return start, length, length < size-512
}

type preconditionResponse struct {
	header http.Header
	status int
}

func (p *preconditionResponse) Header() http.Header            { return p.header }
func (p *preconditionResponse) WriteHeader(status int)         { p.status = status }
func (p *preconditionResponse) Write(data []byte) (int, error) { return len(data), nil }

func filePreconditionStatus(r *http.Request, name string, modified time.Time, etag string, snapshot *snapshotWindow) int {
	probe := &preconditionResponse{header: make(http.Header)}
	probe.header.Set("ETag", etag)
	head := r.Clone(r.Context())
	head.Method = http.MethodHead
	head.Header.Del("Range")
	http.ServeContent(probe, head, name, modified, snapshot)
	return probe.status
}

type snapshotWindow struct {
	size   int64
	pos    int64
	start  int64
	prefix []byte
	window []byte
}

func (s *snapshotWindow) Read(p []byte) (int, error) {
	if s.pos >= s.size {
		return 0, io.EOF
	}
	var source []byte
	if s.pos < int64(len(s.prefix)) {
		source = s.prefix[s.pos:]
	} else if s.pos >= s.start && s.pos-s.start < int64(len(s.window)) {
		source = s.window[s.pos-s.start:]
	} else {
		return 0, io.ErrUnexpectedEOF
	}
	n := copy(p, source)
	s.pos += int64(n)
	return n, nil
}

func (s *snapshotWindow) Seek(offset int64, whence int) (int64, error) {
	position := offset
	switch whence {
	case io.SeekCurrent:
		position += s.pos
	case io.SeekEnd:
		position += s.size
	case io.SeekStart:
	default:
		return 0, errors.New("invalid seek")
	}
	if position < 0 {
		return 0, errors.New("negative seek")
	}
	s.pos = position
	return position, nil
}

type snapshotWindowCapture struct {
	position int64
	snapshot *snapshotWindow
}

func (c *snapshotWindowCapture) Write(p []byte) (int, error) {
	copy(c.snapshot.prefix[min(c.position, int64(len(c.snapshot.prefix))):], p)
	start := max(c.position, c.snapshot.start)
	end := min(c.position+int64(len(p)), c.snapshot.start+int64(len(c.snapshot.window)))
	if start < end {
		copy(c.snapshot.window[start-c.snapshot.start:end-c.snapshot.start], p[start-c.position:end-c.position])
	}
	c.position += int64(len(p))
	return len(p), nil
}

func snapshotWindowFile(source io.Reader, size, start, length int64) (*snapshotWindow, string, error) {
	if size < 0 || size > maxPutSize || start < 0 || length < 0 || start > size || length > size-start {
		return nil, "", errSnapshotTooLarge
	}
	snapshot := &snapshotWindow{size: size, start: start, prefix: make([]byte, min(size, 512)), window: make([]byte, length)}
	hash := sha256.New()
	if _, err := io.CopyN(io.MultiWriter(hash, &snapshotWindowCapture{snapshot: snapshot}), source, size); err != nil {
		if errors.Is(err, io.EOF) || errors.Is(err, io.ErrUnexpectedEOF) {
			return nil, "", errSnapshotChanged
		}
		return nil, "", err
	}
	var extra [1]byte
	if _, err := io.ReadFull(source, extra[:]); err == nil {
		return nil, "", errSnapshotChanged
	} else if !errors.Is(err, io.EOF) {
		return nil, "", err
	}
	return snapshot, `"sha256-` + hex.EncodeToString(hash.Sum(nil)) + `"`, nil
}

func (s *Server) openRegular(rel string) (*os.File, fs.FileInfo, error) {
	if rel == "." {
		return nil, nil, fs.ErrNotExist
	}
	resolved, err := s.resolvePublicPath(rel)
	if err != nil {
		return nil, nil, err
	}
	resolvedInfo, err := s.root.Lstat(resolved)
	if err != nil {
		return nil, nil, err
	}
	if !resolvedInfo.Mode().IsRegular() {
		return nil, nil, errUnsafeFile
	}
	f, err := openRegularCandidate(s.root, resolved)
	if err != nil {
		return nil, nil, err
	}
	info, err := f.Stat()
	if err != nil {
		f.Close()
		return nil, nil, err
	}
	if !info.Mode().IsRegular() {
		f.Close()
		return nil, nil, errUnsafeFile
	}
	current, err := s.resolvePublicPath(rel)
	if err != nil {
		f.Close()
		return nil, nil, err
	}
	currentInfo, err := s.root.Lstat(current)
	if err != nil {
		f.Close()
		return nil, nil, err
	}
	if currentInfo.Mode()&os.ModeSymlink != 0 {
		f.Close()
		return nil, nil, errUnsafeFile
	}
	if current != resolved || !os.SameFile(info, currentInfo) {
		f.Close()
		return nil, nil, errSnapshotChanged
	}
	return f, info, nil
}

func (s *Server) openPublicRegularWithAliases(ctx context.Context, rel string, aliases *privateAliasListing) (*os.File, fs.FileInfo, error) {
	f, info, err := s.openRegular(rel)
	if err != nil {
		return nil, nil, err
	}
	links, err := regularFileLinkCount(f, info)
	if err != nil {
		f.Close()
		return nil, nil, err
	}
	if links > 1 {
		private, err := s.privateFileIdentity(ctx, info, aliases)
		if err != nil || private {
			f.Close()
			if err != nil {
				return nil, nil, err
			}
			return nil, nil, errPrivateAlias
		}
	}
	s.mu.RLock()
	if !s.currentRegularFile(rel, f, info) {
		s.mu.RUnlock()
		f.Close()
		return nil, nil, errSnapshotChanged
	}
	currentInfo, statErr := f.Stat()
	if statErr != nil {
		s.mu.RUnlock()
		f.Close()
		return nil, nil, statErr
	}
	currentLinks, linkErr := regularFileLinkCount(f, currentInfo)
	if linkErr != nil {
		s.mu.RUnlock()
		f.Close()
		return nil, nil, linkErr
	}
	if currentLinks != links && currentLinks > 1 {
		private, aliasErr := s.privateFileIdentity(ctx, currentInfo, aliases)
		if aliasErr != nil {
			s.mu.RUnlock()
			f.Close()
			return nil, nil, aliasErr
		}
		if private {
			s.mu.RUnlock()
			f.Close()
			return nil, nil, errPrivateAlias
		}
	}
	s.mu.RUnlock()
	return f, info, nil
}

func (s *Server) hasPrivateFileIdentity(ctx context.Context, target fs.FileInfo) (bool, error) {
	if !cachePrivateAliases {
		return s.scanPrivateFileIdentities(ctx, target, nil)
	}
	aliases, err := s.privateAliasSnapshot(ctx)
	if err != nil {
		return false, err
	}
	return aliases.matches(ctx, target)
}

func (s *Server) privateAliasSnapshot(ctx context.Context) (*privateAliasListing, error) {
	for {
		if err := ctx.Err(); err != nil {
			return nil, err
		}
		s.privateAliasMu.Lock()
		if check := s.privateAliasPending; check != nil {
			join := check.generation < 31
			if join {
				check.generation++
			}
			s.privateAliasMu.Unlock()
			select {
			case <-ctx.Done():
				return nil, ctx.Err()
			case <-check.done:
			}
			if !join {
				continue
			}
			if errors.Is(check.err, context.Canceled) || errors.Is(check.err, context.DeadlineExceeded) {
				continue
			}
			if check.err != nil {
				return nil, check.err
			}
			return check.aliases, nil
		}
		check := &privateAliasCheck{done: make(chan struct{})}
		s.privateAliasPending = check
		aliases := s.privateAliases
		s.privateAliasMu.Unlock()

		for {
			s.privateAliasMu.Lock()
			generation := check.generation
			s.privateAliasMu.Unlock()
			if aliases == nil || aliases.validate(ctx) != nil {
				if aliases != nil {
					aliases.closeWitness()
				}
				aliases = &privateAliasListing{server: s, cacheable: true, witness: newPrivateAliasWitness()}
				_, check.err = s.scanPrivateFileIdentities(ctx, nil, aliases)
				if check.err == nil {
					check.err = aliases.validate(ctx)
				}
			}
			s.privateAliasMu.Lock()
			if check.err != nil || check.generation == generation {
				break
			}
			s.privateAliasMu.Unlock()
		}
		if check.err == nil {
			check.aliases = aliases
			if aliases.cacheable {
				s.privateAliases = aliases
			} else {
				aliases.closeWitness()
				s.privateAliases = nil
			}
		} else if aliases != nil {
			aliases.closeWitness()
			s.privateAliases = nil
		}
		s.privateAliasPending = nil
		close(check.done)
		s.privateAliasMu.Unlock()
		if check.err != nil {
			return nil, check.err
		}
		return aliases, nil
	}
}

type privateAliasCheck struct {
	done       chan struct{}
	aliases    *privateAliasListing
	err        error
	generation uint64
}

type privateAliasDirectory struct {
	path string
	info fs.FileInfo
}

type privateAliasListing struct {
	server    *Server
	ready     bool
	cacheable bool
	files     []fs.FileInfo
	dirs      []privateAliasDirectory
	witness   *privateAliasWitness
	shared    *privateAliasListing
}

func (a *privateAliasListing) closeWitness() {
	if a.witness != nil {
		a.witness.close()
		a.witness = nil
	}
}

func (s *Server) privateFileIdentity(ctx context.Context, target fs.FileInfo, aliases *privateAliasListing) (bool, error) {
	if aliases == nil {
		return s.hasPrivateFileIdentity(ctx, target)
	}
	if !aliases.ready {
		if cachePrivateAliases {
			snapshot, err := s.privateAliasSnapshot(ctx)
			if err != nil {
				return false, err
			}
			aliases.files = snapshot.files
			aliases.dirs = snapshot.dirs
			if snapshot.cacheable {
				aliases.shared = snapshot
			}
		} else {
			if _, err := s.scanPrivateFileIdentities(ctx, nil, aliases); err != nil {
				return false, err
			}
		}
		aliases.ready = true
	}
	return aliases.matches(ctx, target)
}

func (a *privateAliasListing) matches(ctx context.Context, target fs.FileInfo) (bool, error) {
	if len(a.files) == 0 {
		return false, nil
	}
	ctx, cancel := context.WithTimeout(ctx, privateAliasScanTimeout)
	defer cancel()
	for _, info := range a.files {
		if err := ctx.Err(); err != nil {
			return false, err
		}
		if os.SameFile(target, info) {
			return true, nil
		}
	}
	return false, nil
}

func (a *privateAliasListing) validate(ctx context.Context) error {
	if a.shared != nil {
		current, err := a.server.privateAliasSnapshot(ctx)
		if err != nil {
			return err
		}
		if current != a.shared {
			return errPrivateAliasVerification
		}
		return nil
	}
	ctx, cancel := context.WithTimeout(ctx, privateAliasScanTimeout)
	defer cancel()
	if err := ctx.Err(); err != nil {
		return err
	}
	if a.witness != nil {
		if !a.witness.valid() {
			return errPrivateAliasVerification
		}
		return ctx.Err()
	}
	for _, dir := range a.dirs {
		if err := ctx.Err(); err != nil {
			return err
		}
		current, err := a.server.root.Lstat(dir.path)
		if err != nil || !current.IsDir() || current.Mode()&os.ModeSymlink != 0 ||
			!samePrivateAliasDirectory(dir.info, current) {
			return errPrivateAliasVerification
		}
	}
	return nil
}

func (s *Server) scanPrivateFileIdentities(ctx context.Context, target fs.FileInfo, aliases *privateAliasListing) (bool, error) {
	ctx, cancel := context.WithTimeout(ctx, privateAliasScanTimeout)
	defer cancel()
	queue := []string{"."}
	scanned := 0
	for index := 0; index < len(queue); index++ {
		if err := ctx.Err(); err != nil {
			return false, err
		}
		rel := queue[index]
		dir, err := s.root.Open(rel)
		if err != nil {
			return false, err
		}
		var opened fs.FileInfo
		if aliases != nil {
			if aliases.cacheable && !canCachePrivateAliasDirectory(dir) {
				aliases.cacheable = false
				aliases.closeWitness()
			}
			if aliases.witness != nil && !aliases.witness.add(dir) {
				aliases.closeWitness()
			}
			opened, err = dir.Stat()
			current, statErr := s.root.Lstat(rel)
			if err != nil || statErr != nil || !current.IsDir() || current.Mode()&os.ModeSymlink != 0 || !os.SameFile(opened, current) {
				_ = dir.Close()
				return false, errPrivateAliasVerification
			}
		}
		for {
			entries, readErr := dir.ReadDir(64)
			for _, entry := range entries {
				scanned++
				if scanned > maxPrivateAliasEntries {
					_ = dir.Close()
					return false, errPrivateAliasVerification
				}
				if err := ctx.Err(); err != nil {
					_ = dir.Close()
					return false, err
				}
				child := entry.Name()
				if rel != "." {
					child = path.Join(rel, child)
				}
				info, err := s.root.Lstat(child)
				if err != nil {
					_ = dir.Close()
					return false, err
				}
				if info.Mode().IsRegular() && isPrivatePath(child) {
					if target != nil && os.SameFile(target, info) {
						_ = dir.Close()
						return true, nil
					}
					if aliases != nil && privateInfoMayHaveAlias(info) {
						aliases.files = append(aliases.files, info)
					}
				}
				if info.IsDir() && info.Mode()&os.ModeSymlink == 0 {
					queue = append(queue, child)
				}
			}
			if errors.Is(readErr, io.EOF) || (readErr == nil && len(entries) == 0) {
				if aliases != nil {
					after, statErr := dir.Stat()
					if statErr != nil || !samePrivateAliasDirectory(opened, after) {
						_ = dir.Close()
						return false, errPrivateAliasVerification
					}
					aliases.dirs = append(aliases.dirs, privateAliasDirectory{path: rel, info: after})
				}
				if closeErr := dir.Close(); closeErr != nil && readErr == nil {
					return false, closeErr
				}
				break
			}
			if readErr != nil {
				_ = dir.Close()
				return false, readErr
			}
		}
	}
	return false, nil
}

func fileETag(f *os.File) (string, error) {
	if _, err := f.Seek(0, io.SeekStart); err != nil {
		return "", err
	}
	h := sha256.New()
	if _, err := io.Copy(h, f); err != nil {
		return "", err
	}
	return `"sha256-` + hex.EncodeToString(h.Sum(nil)) + `"`, nil
}
