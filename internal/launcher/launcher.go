// Package launcher serves an embedded player and its adjacent game files.
package launcher

import (
	"bytes"
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"net"
	"net/http"
	"net/url"
	"os"
	"path"
	"sync"
	"time"
)

const (
	maxPutSize              = 256 << 20
	maxSnapshotMemory       = maxPutSize * 2
	maxDAVPathSize          = 64 << 10
	maxDAVEntries           = 100_000
	maxPrivateAliasEntries  = 100_000
	privateAliasScanTimeout = 2 * time.Second
	maxDAVResponseSize      = 4 << 20
	davReadBatchSize        = 128
	maxBackupMarkerSize     = maxDAVPathSize * 2
	maxDeleteLeaseSize      = maxBackupMarkerSize
	defaultGrace            = 500 * time.Millisecond
	defaultStartupTimeout   = 30 * time.Second
	deleteLeaseDuration     = 5 * time.Minute
	standaloneLeaseGrace    = 24 * time.Hour
	cleanupStartupDelay     = 500 * time.Millisecond
	cleanupBatchBudget      = 20 * time.Millisecond
	closeHandlerTimeout     = 5 * time.Second
	davMethods              = "GET, HEAD, PROPFIND, PUT, MKCOL, DELETE, MOVE"
	corsMethods             = davMethods + ", OPTIONS"
	corsHeaders             = "Depth, Destination, Overwrite, If-Match, If-None-Match, Content-Type"
	corsExposeHeaders       = "ETag, Last-Modified, Content-Length, X-Brera-Error"
	methodPropfind          = "PROPFIND"
	methodMkcol             = "MKCOL"
	methodMove              = "MOVE"
	headerContentType       = "Content-Type"
	headerIfMatch           = "If-Match"
	headerIfNoneMatch       = "If-None-Match"
	messageMethodNotAllowed = "method not allowed"
	messagePrecondition     = "precondition failed"
	playerPage              = "player.html"
	sessionPage             = "_session"
)

// Config describes a local player session.
type Config struct {
	Root           string
	HTML           []byte
	Reserved       []string
	Grace          time.Duration
	StartupTimeout time.Duration
	// StaticOnly serves only player.html and _session. Root is optional in this mode.
	StaticOnly bool
	// WindowOwned leaves the server running until Close is called.
	WindowOwned bool
	// AllowedOrigin permits requests from one exact cross-origin WebView host.
	AllowedOrigin string

	// OpenBrowser is called by Run after the listener is ready. Keeping it here
	// makes the platform-specific opener injectable by the program using launcher.
	OpenBrowser func(string) error
	OnExit      func()
}

// Server is a running local player server.
type Server struct {
	listener net.Listener
	http     *http.Server
	root     *os.Root
	host     string
	base     string
	url      string

	html          []byte
	reserved      map[string]struct{}
	reservedNames []string
	grace         time.Duration
	onExit        func()
	staticOnly    bool
	windowOwned   bool
	allowedOrigin string

	mu                     sync.RWMutex
	privateAliasMu         sync.Mutex
	privateAliases         *privateAliasListing
	privateAliasPending    *privateAliasCheck
	snapshotMu             sync.Mutex
	snapshotUsed           int64
	snapshotWitnesses      map[string]snapshotWitness
	snapshotFile           func(io.Reader, int64) (*bytes.Reader, string, error)
	davEntryLimit          int
	davResponseLimit       int
	handlerMu              sync.RWMutex
	handlers               sync.WaitGroup
	closing                bool
	mutationMu             sync.Mutex
	mutations              map[chan struct{}]struct{}
	session                sync.Mutex
	started                bool
	sessionClosed          bool
	active                 int
	generation             uint64
	timer                  *time.Timer
	startup                *time.Timer
	cleanupTimer           *time.Timer
	cleanupStop            chan struct{}
	cleanupWake            chan struct{}
	cleanupDone            chan struct{}
	cleanupMu              sync.Mutex
	cleanupQueue           []string
	cleanupDir             *os.File
	cleanupRel             string
	cleanupArtifactDir     *os.File
	cleanupArtifactsDone   bool
	cleanupPending         []cleanupEntry
	cleanupPendingRel      string
	cleanupPendingArtifact bool
	done                   chan struct{}
	doneOnce               sync.Once
	closeOnce              sync.Once
	closeErr               error
}

type cleanupEntry struct {
	dirEntry os.DirEntry
	info     fs.FileInfo
}

// Start starts a server on an unguessable loopback-only URL.
func Start(ctx context.Context, cfg Config) (*Server, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	root, listener, token, origin, err := serverResources(cfg)
	if err != nil {
		return nil, err
	}
	if err := ctx.Err(); err != nil {
		_ = listener.Close()
		closeRoot(root)
		return nil, err
	}
	grace := positiveDuration(cfg.Grace, defaultGrace)
	startupTimeout := positiveDuration(cfg.StartupTimeout, defaultStartupTimeout)
	s := &Server{
		listener:      listener,
		root:          root,
		host:          listener.Addr().String(),
		base:          "/" + token + "/",
		reserved:      make(map[string]struct{}, len(cfg.Reserved)),
		grace:         grace,
		onExit:        cfg.OnExit,
		staticOnly:    cfg.StaticOnly,
		windowOwned:   cfg.WindowOwned,
		allowedOrigin: origin,
		done:          make(chan struct{}),
	}
	if root != nil {
		s.cleanupTimer = time.NewTimer(standaloneLeaseGrace)
		s.cleanupStop = make(chan struct{})
		s.cleanupWake = make(chan struct{}, 1)
		s.cleanupDone = make(chan struct{})
		s.cleanupQueue = []string{"."}
	}
	for _, name := range cfg.Reserved {
		if name != "" && path.Base(name) == name {
			s.reserved[asciiFold(name)] = struct{}{}
			s.reservedNames = append(s.reservedNames, name)
		}
	}
	s.html = append([]byte(nil), cfg.HTML...)
	s.url = "http://" + s.host + s.base + playerPage
	s.http = &http.Server{
		Handler:           http.HandlerFunc(s.serveHTTP),
		ReadHeaderTimeout: 5 * time.Second,
		IdleTimeout:       30 * time.Second,
		MaxHeaderBytes:    16 << 10,
	}
	if s.root != nil {
		s.startCleanupRunner()
	}
	go func() {
		_ = s.http.Serve(listener)
	}()
	if !s.windowOwned {
		s.session.Lock()
		s.startup = time.AfterFunc(startupTimeout, s.finishIfNotStarted)
		s.session.Unlock()
	}
	go func() {
		select {
		case <-ctx.Done():
			_ = s.Close()
		case <-s.done:
		}
	}()
	return s, nil
}

func serverResources(cfg Config) (*os.Root, net.Listener, string, string, error) {
	if cfg.Root == "" && !cfg.StaticOnly {
		return nil, nil, "", "", errors.New("launcher root is required")
	}
	if len(cfg.HTML) == 0 {
		return nil, nil, "", "", errors.New("launcher HTML is required")
	}
	origin, err := allowedOrigin(cfg.AllowedOrigin)
	if err != nil {
		return nil, nil, "", "", err
	}
	var root *os.Root
	if !cfg.StaticOnly {
		root, err = os.OpenRoot(cfg.Root)
		if err != nil {
			return nil, nil, "", "", fmt.Errorf("open game root: %w", err)
		}
	}
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		closeRoot(root)
		return nil, nil, "", "", fmt.Errorf("listen: %w", err)
	}
	token, err := randomToken()
	if err != nil {
		listener.Close()
		closeRoot(root)
		return nil, nil, "", "", err
	}
	return root, listener, token, origin, nil
}

func closeRoot(root *os.Root) {
	if root != nil {
		_ = root.Close()
	}
}

func positiveDuration(value, fallback time.Duration) time.Duration {
	if value > 0 {
		return value
	}
	return fallback
}

// Run starts the server, calls Config.OpenBrowser when set, and waits for the
// browser session to finish or for ctx to be canceled.
func Run(ctx context.Context, cfg Config) error {
	if cfg.WindowOwned {
		return errors.New("launcher Run does not support WindowOwned")
	}
	s, err := Start(ctx, cfg)
	if err != nil {
		return err
	}
	defer s.Close()
	if cfg.OpenBrowser != nil {
		if err := cfg.OpenBrowser(s.URL()); err != nil {
			return fmt.Errorf("open browser: %w", err)
		}
	}
	select {
	case <-ctx.Done():
		return ctx.Err()
	case <-s.Done():
		return nil
	}
}

// URL is the tokenized player URL.
func (s *Server) URL() string { return s.url }

// RootInfo returns information about the directory actually opened by the server.
func (s *Server) RootInfo() (os.FileInfo, error) {
	if s.root == nil {
		return nil, fs.ErrNotExist
	}
	return s.root.Stat(".")
}

// Done closes after all sessions have been gone for Config.Grace, or when no
// session arrives before Config.StartupTimeout.
func (s *Server) Done() <-chan struct{} { return s.done }

// Close stops serving and releases the game root.
func (s *Server) Close() error {
	s.closeOnce.Do(func() {
		s.handlerMu.Lock()
		s.closing = true
		s.handlerMu.Unlock()
		s.session.Lock()
		s.sessionClosed = true
		if s.timer != nil {
			s.timer.Stop()
		}
		if s.startup != nil {
			s.startup.Stop()
		}
		if s.cleanupTimer != nil {
			s.cleanupTimer.Stop()
		}
		s.session.Unlock()
		s.closeErr = s.http.Close()
		if s.cleanupStop != nil {
			close(s.cleanupStop)
		}
		workDone := make(chan struct{})
		go func() {
			s.handlers.Wait()
			if s.cleanupDone != nil {
				<-s.cleanupDone
			}
			close(workDone)
		}()
		closeResources := func(recordError bool) {
			s.privateAliasMu.Lock()
			if s.privateAliases != nil {
				s.privateAliases.closeWitness()
				s.privateAliases = nil
			}
			s.privateAliasMu.Unlock()
			if s.root != nil {
				if closeErr := s.root.Close(); recordError && s.closeErr == nil {
					s.closeErr = closeErr
				}
			}
			s.finish()
		}
		select {
		case <-workDone:
			closeResources(true)
		case <-time.After(closeHandlerTimeout):
			if s.closeErr == nil {
				s.closeErr = context.DeadlineExceeded
			}
			go func() {
				<-workDone
				closeResources(false)
			}()
		}
	})
	return s.closeErr
}

func (s *Server) startCleanupRunner() {
	go func() {
		defer close(s.cleanupDone)
		startup := time.NewTimer(cleanupStartupDelay)
		defer startup.Stop()
		select {
		case <-s.cleanupStop:
			return
		case <-startup.C:
		case <-s.cleanupWake:
		}
		if !s.runCleanupTraversal() {
			return
		}
		for {
			select {
			case <-s.cleanupStop:
				return
			case <-s.cleanupWake:
				if !s.runCleanupTraversal() {
					return
				}
			case <-s.cleanupTimer.C:
				s.resetCleanupTraversal()
				if !s.runCleanupTraversal() {
					return
				}
				s.cleanupTimer.Reset(standaloneLeaseGrace)
			}
		}
	}()
}

func (s *Server) runCleanupTraversal() bool {
	for {
		if s.cleanupLeaseBatch() {
			return !s.cleanupStopped()
		}
		timer := time.NewTimer(time.Millisecond)
		select {
		case <-s.cleanupStop:
			timer.Stop()
			s.closeCleanupDir()
			return false
		case <-timer.C:
		}
	}
}

func (s *Server) resetCleanupTraversal() {
	s.cleanupMu.Lock()
	defer s.cleanupMu.Unlock()
	s.closeCleanupDirLocked()
	s.cleanupQueue = []string{"."}
	s.cleanupArtifactsDone = false
}

func (s *Server) finish() {
	s.doneOnce.Do(func() {
		close(s.done)
		if s.onExit != nil {
			go s.onExit()
		}
	})
}

func randomToken() (string, error) {
	b := make([]byte, 32)
	if _, err := rand.Read(b); err != nil {
		return "", fmt.Errorf("random launcher token: %w", err)
	}
	return hex.EncodeToString(b), nil
}

func allowedOrigin(value string) (string, error) {
	if value == "" {
		return "", nil
	}
	u, err := url.Parse(value)
	if err != nil || (u.Scheme != "http" && u.Scheme != "https") || u.Host == "" || u.User != nil || u.Path != "" || u.RawQuery != "" || u.Fragment != "" {
		return "", errors.New("invalid launcher allowed origin")
	}
	return value, nil
}

var errUnsafeFile = errors.New("unsafe file type")
var errPrivateAlias = errors.New("file aliases a private artifact")
var errPrivateAliasVerification = errors.New("private alias verification limit exceeded")
var errSnapshotTooLarge = errors.New("file exceeds snapshot limit")
var errSnapshotChanged = errors.New("file changed while reading")
var errSymlinkDirectory = errors.New("symlink directory")
var errReadDirectory = errors.New("read directory")
var errDAVResponseTooLarge = errors.New("DAV response too large")
var errReserved = errors.New("reserved path")
