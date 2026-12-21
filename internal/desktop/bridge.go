package desktop

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"brera/internal/launcher"

	"github.com/crgimenes/glaze"
)

var (
	errPageChanged = errors.New("BRERA_DESKTOP_PAGE_CHANGED: desktop page session has changed")
	errPageExpired = errors.New("BRERA_DESKTOP_PAGE_EXPIRED: desktop page session has expired")
	errPageRetired = errors.New("BRERA_DESKTOP_PAGE_RETIRED: desktop page session has retired")
)

type directoryMount struct {
	MountID          string   `json:"mountId"`
	URL              string   `json:"url"`
	Name             string   `json:"name"`
	Identity         string   `json:"identity"`
	Aliases          []string `json:"aliases,omitempty"`
	AmbiguousAliases []string `json:"ambiguousAliases,omitempty"`
	Canonical        string   `json:"canonicalIdentity,omitempty"`
	Warning          string   `json:"warning,omitempty"`
}

type mountedServer interface {
	URL() string
	Close() error
}

type trackedDirectory struct {
	identity  string
	canonical string
	file      *os.File
}

type quickTransaction struct {
	key     string
	session string
	mu      sync.RWMutex
	release func()
}

type bridge struct {
	reserved          []string
	nonce             string
	pickDir           func(glaze.FileDialogOptions) (string, error)
	start             func(string) (mountedServer, error)
	randomID          func() (string, error)
	now               func() time.Time
	lease             time.Duration
	grace             time.Duration
	mu                sync.Mutex
	mounts            map[string]mountedServer
	projectRoots      map[string]string
	closingMounts     map[string]map[chan struct{}]struct{}
	session           string
	expiredSession    string
	sessionRevision   uint64
	playerGeneration  uint64
	retired           map[string]struct{}
	seen              time.Time
	overdue           time.Time
	picking           bool
	closed            bool
	restarting        bool
	playerMode        bool
	restartPaths      map[string]string
	rootMutations     func() <-chan struct{}
	selectedDirs      []trackedDirectory
	done              chan struct{}
	closeWait         time.Duration
	mountWG           sync.WaitGroup
	pickerWG          sync.WaitGroup
	releaseWG         sync.WaitGroup
	operationWG       sync.WaitGroup
	restartWG         sync.WaitGroup
	closeOnce         sync.Once
	settings          *settingsStore
	quick             *quickStore
	extensions        *extensionStore
	quickTransactions map[string]*quickTransaction
	directories       *directoryRegistry
	terminate         func()
	restart           func(RestartContext) error
	measureMemory     func(func() bool) (int64, error)
}

const (
	desktopSessionLease   = 10 * time.Minute
	desktopSessionSweep   = 30 * time.Second
	desktopSessionGrace   = time.Minute
	desktopSessionIDLimit = 256
	desktopSessionLimit   = 1024
	desktopMountCloseWait = 6 * time.Second
)

const directoryRegistryWarning = "Directory history could not be saved; this directory remains available for this session."

func newBridge(
	ctx context.Context,
	origin string,
	reserved []string,
	pickDir func(glaze.FileDialogOptions) (string, error),
) (*bridge, error) {
	nonce, err := randomID()
	if err != nil {
		return nil, err
	}
	b := &bridge{
		reserved:      append([]string(nil), reserved...),
		nonce:         nonce,
		pickDir:       pickDir,
		randomID:      randomID,
		now:           time.Now,
		lease:         desktopSessionLease,
		grace:         desktopSessionGrace,
		closeWait:     desktopMountCloseWait,
		mounts:        make(map[string]mountedServer),
		projectRoots:  make(map[string]string),
		retired:       make(map[string]struct{}),
		measureMemory: processMemoryUsage,
		settings:      newSettingsStore(),
		quick:         newQuickStore(),
		extensions:    newExtensionStore(),
		directories:   defaultDirectoryRegistry(),
		done:          make(chan struct{}),
	}
	b.start = func(root string) (mountedServer, error) {
		return launcher.Start(ctx, launcher.Config{
			Root:          root,
			HTML:          []byte("<!doctype html><title>Brera mount</title>"),
			Reserved:      b.reserved,
			WindowOwned:   true,
			AllowedOrigin: origin,
		})
	}
	go b.watch(ctx)
	return b, nil
}

func (b *bridge) listExtensions(nonce string) ([]extensionEntry, error) {
	if err := b.authorize(nonce); err != nil {
		return nil, err
	}
	if !b.startOperation() {
		return nil, errors.New("desktop bridge is unavailable")
	}
	defer b.operationWG.Done()
	return b.extensions.list()
}

func (b *bridge) removeDamagedExtension(key, nonce string) error {
	if err := b.authorize(nonce); err != nil {
		return err
	}
	if !b.startOperation() {
		return errors.New("desktop bridge is unavailable")
	}
	defer b.operationWG.Done()
	return b.extensions.removeDamaged(key)
}

func (b *bridge) readExtension(id, nonce string) (string, error) {
	if err := b.authorize(nonce); err != nil {
		return "", err
	}
	if !b.startOperation() {
		return "", errors.New("desktop bridge is unavailable")
	}
	defer b.operationWG.Done()
	return b.extensions.read(id)
}

func (b *bridge) installExtension(id, archive, nonce string) error {
	if err := b.authorize(nonce); err != nil {
		return err
	}
	if !b.startOperation() {
		return errors.New("desktop bridge is unavailable")
	}
	defer b.operationWG.Done()
	return b.extensions.install(id, archive)
}

func (b *bridge) removeExtension(id, nonce string) error {
	if err := b.authorize(nonce); err != nil {
		return err
	}
	if !b.startOperation() {
		return errors.New("desktop bridge is unavailable")
	}
	defer b.operationWG.Done()
	return b.extensions.remove(id)
}

func (b *bridge) readSettings(key, nonce string) (string, error) {
	if err := b.authorize(nonce); err != nil {
		return "", err
	}
	if !b.startOperation() {
		return "", errors.New("desktop bridge is unavailable")
	}
	defer b.operationWG.Done()
	return b.settings.read(key)
}

func (b *bridge) beginSettingsWriter(nonce string) (uint64, error) {
	if err := b.authorize(nonce); err != nil {
		return 0, err
	}
	if !b.startOperation() {
		return 0, errors.New("desktop bridge is unavailable")
	}
	defer b.operationWG.Done()
	return b.settings.beginWriter(), nil
}

func (b *bridge) writeSettings(key, value string, epoch, sequence uint64, nonce string) error {
	if err := b.authorize(nonce); err != nil {
		return err
	}
	if !b.startOperation() {
		return errors.New("desktop bridge is unavailable")
	}
	defer b.operationWG.Done()
	return b.settings.writeWithSequence(key, value, epoch, sequence)
}

func (b *bridge) compareSettings(key, expected, next string, epoch, sequence uint64, nonce string) (bool, error) {
	if err := b.authorize(nonce); err != nil {
		return false, err
	}
	if !b.startOperation() {
		return false, errors.New("desktop bridge is unavailable")
	}
	defer b.operationWG.Done()
	return b.settings.compareAndWriteWithSequence(key, expected, next, epoch, sequence)
}

func (b *bridge) tryLockQuickSave(key, session, nonce string) (string, error) {
	if err := b.authorize(nonce); err != nil {
		return "", err
	}
	if err := validateQuickKey(key); err != nil {
		return "", err
	}
	if session == "" || len(session) > desktopSessionIDLimit {
		return "", errors.New("invalid desktop page session")
	}
	if !b.startOperation() {
		return "", errors.New("desktop bridge is unavailable")
	}
	defer b.operationWG.Done()
	b.mu.Lock()
	active := !b.closed && !b.restarting && b.session == session
	store := b.quick
	b.mu.Unlock()
	if !active {
		return "", errPageChanged
	}
	if store == nil || store.directory == "" {
		return "", errors.New("desktop quick-save path is unavailable")
	}
	release, acquired, err := tryAcquireQuickFileLock(store.directory, key+".transaction")
	if err != nil || !acquired {
		return "", err
	}
	token, err := randomID()
	if err != nil {
		release()
		return "", err
	}
	b.mu.Lock()
	if b.closed || b.restarting || b.session != session || len(b.quickTransactions) >= desktopSessionLimit {
		b.mu.Unlock()
		release()
		return "", errors.New("desktop page session has changed or exceeded its quick-save limit")
	}
	if b.quickTransactions == nil {
		b.quickTransactions = make(map[string]*quickTransaction)
	}
	b.quickTransactions[token] = &quickTransaction{key: key, session: session, release: release}
	b.mu.Unlock()
	return token, nil
}

func (b *bridge) unlockQuickSave(token, session, nonce string) error {
	if err := b.authorize(nonce); err != nil {
		return err
	}
	if !b.startOperation() {
		return errors.New("desktop bridge is unavailable")
	}
	defer b.operationWG.Done()
	b.mu.Lock()
	transaction, ok := b.quickTransactions[token]
	if ok && transaction.session != session {
		b.mu.Unlock()
		return errors.New("desktop quick-save session has changed")
	}
	delete(b.quickTransactions, token)
	b.mu.Unlock()
	if ok {
		transaction.mu.Lock()
		transaction.release()
		transaction.mu.Unlock()
	}
	return nil
}

func (b *bridge) checkQuickSaveLock(key, token, session, nonce string) (bool, error) {
	if err := b.authorize(nonce); err != nil {
		return false, err
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	transaction := b.quickTransactions[token]
	return !b.closed && !b.restarting && b.session == session && transaction != nil && transaction.session == session && transaction.key == key, nil
}

func (b *bridge) withQuickSaveLock(key, token, session, nonce string, operation func() error) error {
	if err := b.authorize(nonce); err != nil {
		return err
	}
	if !b.startOperation() {
		return errors.New("desktop bridge is unavailable")
	}
	defer b.operationWG.Done()
	b.mu.Lock()
	transaction := b.quickTransactions[token]
	if b.closed || b.restarting || b.session != session || transaction == nil || transaction.session != session || transaction.key != key {
		b.mu.Unlock()
		return errors.New("desktop quick-save session has changed")
	}
	transaction.mu.RLock()
	b.mu.Unlock()
	defer transaction.mu.RUnlock()
	return operation()
}

func (b *bridge) readQuickSave(key, nonce string) (string, error) {
	if err := b.authorize(nonce); err != nil {
		return "", err
	}
	if !b.startOperation() {
		return "", errors.New("desktop bridge is unavailable")
	}
	defer b.operationWG.Done()
	return b.quick.read(key)
}

func (b *bridge) writeQuickSave(key, value string, authoritative bool, token, session, nonce string) error {
	return b.withQuickSaveLock(key, token, session, nonce, func() error {
		return b.quick.write(key, value, authoritative)
	})
}

func (b *bridge) quickSaveAuthoritative(key, nonce string) (bool, error) {
	if err := b.authorize(nonce); err != nil {
		return false, err
	}
	if !b.startOperation() {
		return false, errors.New("desktop bridge is unavailable")
	}
	defer b.operationWG.Done()
	return b.quick.authoritative(key)
}

func (b *bridge) clearQuickSaveAuthority(key, token, session, nonce string) error {
	return b.withQuickSaveLock(key, token, session, nonce, func() error {
		return b.quick.clearAuthority(key)
	})
}

func (b *bridge) finalizeQuickSave(key, expected, token, session, nonce string) (bool, error) {
	var finalized bool
	err := b.withQuickSaveLock(key, token, session, nonce, func() error {
		var err error
		finalized, err = b.quick.finalizeIfJournal(key, expected)
		return err
	})
	return finalized, err
}

func (b *bridge) discardQuickSaveJournal(key, expected, token, session, nonce string) (bool, error) {
	var discarded bool
	err := b.withQuickSaveLock(key, token, session, nonce, func() error {
		var err error
		discarded, err = b.quick.discardIfJournal(key, expected)
		return err
	})
	return discarded, err
}

func (b *bridge) readQuickSaveJournal(key, nonce string) (string, error) {
	if err := b.authorize(nonce); err != nil {
		return "", err
	}
	if !b.startOperation() {
		return "", errors.New("desktop bridge is unavailable")
	}
	defer b.operationWG.Done()
	return b.quick.readJournal(key)
}

func (b *bridge) writeQuickSaveJournal(key, value, token, session, nonce string) error {
	return b.withQuickSaveLock(key, token, session, nonce, func() error {
		return b.quick.writeJournal(key, value)
	})
}

func (b *bridge) quit(nonce, session string) error {
	if nonce == "" || nonce != b.nonce {
		return errors.New("invalid desktop bridge nonce")
	}
	b.mu.Lock()
	if b.closed || b.restarting {
		b.mu.Unlock()
		return errors.New("desktop bridge is unavailable")
	}
	if session == "" || len(session) > desktopSessionIDLimit || b.session != session {
		b.mu.Unlock()
		return errPageChanged
	}
	terminate := b.terminate
	if terminate == nil {
		b.mu.Unlock()
		return errors.New("desktop quit is unavailable")
	}
	b.closed = true
	b.transitionSessionLocked("", time.Time{})
	b.closeSelectedDirsLocked()
	b.mu.Unlock()
	b.closeOnce.Do(func() { close(b.done) })
	terminate()
	return nil
}

func (b *bridge) getMemoryUsage(nonce, session string) (string, error) {
	if err := b.authorize(nonce); err != nil {
		return "", err
	}
	if session == "" || len(session) > desktopSessionIDLimit {
		return "", errors.New("invalid desktop page session")
	}
	b.mu.Lock()
	if b.closed || b.restarting {
		b.mu.Unlock()
		return "", errors.New("desktop bridge is unavailable")
	}
	if b.session != session {
		b.mu.Unlock()
		return "", errPageChanged
	}
	revision := b.sessionRevision
	measure := b.measureMemory
	b.operationWG.Add(1)
	b.mu.Unlock()
	defer b.operationWG.Done()
	if measure == nil {
		return "", errors.New("memory usage is unavailable")
	}
	current := func() bool {
		b.mu.Lock()
		defer b.mu.Unlock()
		return !b.closed && !b.restarting && b.session == session && b.sessionRevision == revision
	}
	value, err := measure(current)
	if err != nil {
		return "", err
	}
	if !current() {
		return "", errMemoryUsageCancelled
	}
	if value < 0 {
		return "", errors.New("memory usage is negative")
	}
	return strconv.FormatInt(value, 10), nil
}

func (b *bridge) restartProcess(raw, nonce, session string) error {
	if err := b.authorize(nonce); err != nil {
		return err
	}
	context, err := decodeRestartContext(raw)
	if err != nil {
		return err
	}
	if b.playerMode != (context.Project.Kind == "player") {
		return errors.New("restart project does not match desktop mode")
	}
	var identities []string
	if context.Project.Kind == "desktop" {
		identities = append(identities, context.Project.Identity)
	}
	if context.Extension != nil && context.Extension.Kind == "desktop" {
		identities = append(identities, context.Extension.Identity)
	}
	for _, source := range context.Extensions {
		if source.Kind == "desktop" {
			identities = append(identities, source.Identity)
		}
	}
	if len(identities) != 0 {
		if b.directories == nil {
			return errors.New("directory registry is unavailable")
		}
		directories, err := b.directories.prepareForRestart(identities, b.restartPaths)
		if err != nil {
			return fmt.Errorf("invalid restart selection: %w", err)
		}
		context.directories = directories
	}
	b.mu.Lock()
	if b.closed {
		b.mu.Unlock()
		return errors.New("desktop bridge is closed")
	}
	if b.restarting {
		b.mu.Unlock()
		return errors.New("desktop restart is already in progress")
	}
	if session == "" || len(session) > desktopSessionIDLimit || b.session != session {
		b.mu.Unlock()
		return errPageChanged
	}
	if b.picking {
		b.mu.Unlock()
		return errors.New("desktop directory picker is busy")
	}
	if b.terminate == nil {
		b.mu.Unlock()
		return errors.New("desktop quit is unavailable")
	}
	restart := b.restart
	if restart == nil {
		b.mu.Unlock()
		return errors.New("desktop restart is unavailable")
	}
	b.restarting = true
	b.restartWG.Add(1)
	b.mu.Unlock()
	defer b.restartWG.Done()

	b.operationWG.Wait()
	b.pickerWG.Wait()
	b.releaseWG.Wait()
	b.mu.Lock()
	if b.closed || !b.restarting {
		b.mu.Unlock()
		return errors.New("desktop bridge closed before restart")
	}
	for _, directory := range context.directories {
		for _, selected := range b.selectedDirs {
			if selected.identity != directory.Identity {
				continue
			}
			opened, openErr := selected.file.Stat()
			current, statErr := os.Stat(directory.Path)
			if openErr != nil || statErr != nil || !os.SameFile(opened, current) {
				b.restarting = false
				b.mu.Unlock()
				return errors.New("selected directory changed before restart")
			}
		}
	}
	restart = b.restart
	terminate := b.terminate
	b.mu.Unlock()
	if restart == nil || terminate == nil {
		b.mu.Lock()
		if !b.closed {
			b.restarting = false
		}
		b.mu.Unlock()
		return errors.New("desktop restart is unavailable")
	}
	context.Restarted = true
	if err := restart(*context); err != nil {
		b.mu.Lock()
		if !b.closed {
			b.restarting = false
		}
		b.mu.Unlock()
		return err
	}
	terminate()
	return nil
}

func (b *bridge) beginDirectoryPicker(kind, nonce, session, identity string, requireIdentity bool) (func(), error) {
	if err := b.authorize(nonce); err != nil {
		return nil, err
	}
	if kind != "project" && kind != "extension" {
		return nil, errors.New("invalid directory kind")
	}
	if session == "" || len(session) > desktopSessionIDLimit {
		return nil, errors.New("invalid desktop page session")
	}
	if requireIdentity && (identity == "" || len(identity) > maxDirectoryRegistryIdentity) {
		return nil, errors.New("invalid remembered directory")
	}
	b.mu.Lock()
	active := !b.closed && !b.restarting && b.session == session
	if active && b.picking {
		b.mu.Unlock()
		return nil, errors.New("desktop directory picker is busy")
	}
	if active {
		b.picking = true
		b.pickerWG.Add(1)
	}
	b.mu.Unlock()
	if !active {
		return nil, errPageChanged
	}
	return func() {
		b.mu.Lock()
		b.picking = false
		b.mu.Unlock()
		b.pickerWG.Done()
	}, nil
}

func (b *bridge) mountDirectory(session, root, identity, serveError string, expected os.FileInfo) (*directoryMount, error) {
	if identity != "" && stableDirectoryIdentity(root) != identity {
		return nil, errors.New(serveError)
	}
	before, beforeErr := os.Stat(root)
	if expected != nil && (beforeErr != nil || !os.SameFile(expected, before)) {
		return nil, errors.New(serveError)
	}
	server, err := b.start(root)
	if err != nil {
		return nil, errors.New(serveError)
	}
	if opened, ok := server.(interface{ RootInfo() (os.FileInfo, error) }); ok {
		info, err := opened.RootInfo()
		if beforeErr != nil || err != nil || !info.IsDir() || !os.SameFile(before, info) {
			_ = server.Close()
			return nil, errors.New(serveError)
		}
	}
	if beforeErr == nil {
		after, err := os.Stat(root)
		if err != nil || !after.IsDir() || !os.SameFile(before, after) || identity != "" && stableDirectoryIdentity(root) != identity {
			_ = server.Close()
			return nil, errors.New(serveError)
		}
	}
	id, err := b.randomID()
	if err != nil {
		_ = server.Close()
		return nil, err
	}
	b.mu.Lock()
	closed := b.closed
	stale := session != b.session
	if closed || stale {
		b.mu.Unlock()
		_ = server.Close()
		if closed {
			return nil, errors.New("desktop bridge is closed")
		}
		return nil, errPageChanged
	}
	b.mounts[id] = server
	b.mu.Unlock()
	if identity == "" {
		identity = stableDirectoryIdentity(root)
	}
	return &directoryMount{
		MountID:  id,
		URL:      directoryURL(server.URL()),
		Name:     normalizeRestartSourceName(filepath.Base(filepath.Clean(root))),
		Identity: identity,
	}, nil
}

func (b *bridge) pick(kind, nonce, session string) (*directoryMount, error) {
	release, err := b.beginDirectoryPicker(kind, nonce, session, "", false)
	if err != nil {
		return nil, err
	}
	defer release()
	root, err := b.pickDirectory(glaze.FileDialogOptions{Title: dialogTitle(kind)})
	if err != nil {
		return nil, err
	}
	if root == "" {
		return nil, nil
	}
	canonical, err := canonicalDirectoryPath(root)
	if err != nil {
		return nil, errors.New("unable to serve selected directory")
	}
	identity := canonicalDirectoryIdentity(canonical)
	mount, err := b.mountDirectory(session, canonical, identity, "unable to serve selected directory", nil)
	if err != nil {
		return nil, err
	}
	mount.Name = normalizeRestartSourceName(filepath.Base(filepath.Clean(root)))
	if kind == "project" {
		b.mu.Lock()
		if b.mounts[mount.MountID] != nil {
			b.projectRoots[mount.MountID] = canonical
		}
		b.mu.Unlock()
	}
	b.rememberDirectory(mount, canonical)
	return mount, nil
}

func (b *bridge) rememberDirectory(mount *directoryMount, canonical string) {
	if b.directories == nil {
		mount.Warning = directoryRegistryWarning
	} else if err := b.directories.remember(mount.Identity, canonical); err != nil {
		if errors.Is(err, errDirectoryPathEncoding) {
			mount.Warning = "Directory path contains non-UTF-8 bytes. Rename it using UTF-8 to save it in directory history."
		} else {
			mount.Warning = directoryRegistryWarning
		}
	}
	mount.Aliases = b.directoryAliases(mount, canonical)
}

func (b *bridge) openGame(nonce, session, parentID, path string) (*directoryMount, error) {
	release, err := b.beginDirectoryPicker("project", nonce, session, "", false)
	if err != nil {
		return nil, err
	}
	defer release()
	if !fs.ValidPath(path) || path == "." || strings.Contains(path, `\`) || strings.Count(path, "/") > 1 {
		return nil, errors.New("invalid game directory")
	}
	b.mu.Lock()
	parent, ok := b.projectRoots[parentID]
	server := b.mounts[parentID]
	b.mu.Unlock()
	if !ok || server == nil {
		return nil, errors.New("project directory is unavailable")
	}
	root, err := os.OpenRoot(parent)
	if err != nil {
		return nil, errors.New("project directory is unavailable")
	}
	defer root.Close()
	parentInfo, err := root.Stat(".")
	if err != nil {
		return nil, errors.New("project directory is unavailable")
	}
	if mounted, ok := server.(interface{ RootInfo() (os.FileInfo, error) }); ok {
		info, err := mounted.RootInfo()
		if err != nil || !os.SameFile(parentInfo, info) {
			return nil, errors.New("project directory has changed")
		}
	}
	child, err := root.OpenRoot(path)
	if err != nil {
		return nil, errors.New("game directory is unavailable")
	}
	defer child.Close()
	childInfo, err := child.Stat(".")
	if err != nil {
		return nil, errors.New("game directory is unavailable")
	}
	canonical, err := canonicalDirectoryPath(filepath.Join(parent, filepath.FromSlash(path)))
	if err != nil {
		return nil, errors.New("game directory is unavailable")
	}
	relative, err := filepath.Rel(parent, canonical)
	if err != nil || relative == "." || relative == ".." || strings.HasPrefix(relative, ".."+string(filepath.Separator)) {
		return nil, errors.New("game directory is outside the project directory")
	}
	identity := canonicalDirectoryIdentity(canonical)
	mount, err := b.mountDirectory(session, canonical, identity, "unable to serve game directory", childInfo)
	if err != nil {
		return nil, err
	}
	b.mu.Lock()
	current := b.mounts[parentID] == server && b.projectRoots[parentID] == parent
	b.mu.Unlock()
	if !current {
		_ = b.release(mount.MountID, nonce)
		return nil, errors.New("project directory has changed")
	}
	b.rememberDirectory(mount, canonical)
	return mount, nil
}

func (b *bridge) reopen(kind, nonce, session, identity string) (*directoryMount, error) {
	release, err := b.beginDirectoryPicker(kind, nonce, session, identity, true)
	if err != nil {
		return nil, err
	}
	defer release()
	if b.directories == nil {
		return nil, errors.New("directory registry is unavailable")
	}
	root, fromRestart := b.restartPaths[identity]
	ok := fromRestart
	if !fromRestart {
		root, ok = b.directories.resolve(identity)
	}
	if !ok || !validReopenDirectory(identity, root) {
		return nil, errors.New("remembered directory is unavailable")
	}
	mount, err := b.mountDirectory(session, root, identity, "unable to serve remembered directory", nil)
	if err != nil {
		return nil, err
	}
	var historyErr error
	if fromRestart {
		historyErr = b.directories.remember(identity, root)
	} else {
		historyErr = b.directories.promote(identity)
	}
	if historyErr != nil {
		mount.Warning = directoryRegistryWarning
	}
	mount.Aliases = b.directoryAliases(mount, root)
	return mount, nil
}

func (b *bridge) directoryAliases(mount *directoryMount, root string) []string {
	file, err := openTrackedDirectory(root)
	if err != nil {
		return nil
	}
	info, err := file.Stat()
	if err != nil || !info.IsDir() {
		_ = file.Close()
		return nil
	}
	b.mu.Lock()
	server := b.mounts[mount.MountID]
	b.mu.Unlock()
	if server == nil {
		_ = file.Close()
		return nil
	}
	if opened, ok := server.(interface{ RootInfo() (os.FileInfo, error) }); ok {
		mounted, err := opened.RootInfo()
		if err != nil || !os.SameFile(info, mounted) {
			_ = file.Close()
			return nil
		}
	}
	b.mu.Lock()
	if b.closed || b.mounts[mount.MountID] != server {
		b.mu.Unlock()
		_ = file.Close()
		return nil
	}
	var aliases []string
	for index, selected := range slices.Backward(b.selectedDirs) {
		if selected.identity == mount.Identity {
			_ = selected.file.Close()
			b.selectedDirs = append(b.selectedDirs[:index], b.selectedDirs[index+1:]...)
			continue
		}
		if sameSelectedDirectory(file, selected.file) {
			aliases = append(aliases, selected.identity)
			if selected.canonical != "" && !slices.Contains(aliases, selected.canonical) {
				aliases = append(aliases, selected.canonical)
			}
		}
	}
	if len(b.selectedDirs) == maxDirectoryRegistryEntries {
		_ = b.selectedDirs[0].file.Close()
		b.selectedDirs = b.selectedDirs[1:]
	}
	b.selectedDirs = append(b.selectedDirs, trackedDirectory{identity: mount.Identity, file: file})
	b.mu.Unlock()
	if b.directories != nil {
		canonical, stored, ambiguous, err := b.directories.verifiedAliases(mount.Identity, root, file)
		if err != nil {
			warning := "Directory alias history is unavailable; Quick Saves may be separated."
			if mount.Warning != "" {
				mount.Warning += " "
			}
			mount.Warning += warning
		} else {
			mount.Canonical = canonical
			mount.AmbiguousAliases = ambiguous
			b.mu.Lock()
			for index := range b.selectedDirs {
				if b.selectedDirs[index].file == file {
					b.selectedDirs[index].canonical = canonical
					break
				}
			}
			b.mu.Unlock()
			for _, alias := range stored {
				if !slices.Contains(aliases, alias) {
					aliases = append(aliases, alias)
				}
			}
		}
	}
	return aliases
}

func (b *bridge) closeSelectedDirsLocked() {
	for _, selected := range b.selectedDirs {
		_ = selected.file.Close()
	}
	b.selectedDirs = nil
}

func stableDirectoryIdentity(root string) string {
	path, err := filepath.Abs(root)
	if err == nil {
		path = filepath.Clean(path)
		if resolved, resolveErr := filepath.EvalSymlinks(path); resolveErr == nil {
			path = filepath.Clean(resolved)
		}
	}
	return canonicalDirectoryIdentity(path)
}

func canonicalDirectoryIdentity(path string) string {
	digest := sha256.Sum256([]byte("brera-native-directory\x00" + path))
	return "native-path:" + hex.EncodeToString(digest[:])
}

func (b *bridge) begin(session, nonce string) error {
	if err := b.authorize(nonce); err != nil {
		return err
	}
	if session == "" || len(session) > desktopSessionIDLimit {
		return errors.New("invalid desktop page session")
	}
	if !b.startOperation() {
		return errors.New("desktop bridge is closed")
	}
	defer b.operationWG.Done()
	b.mu.Lock()
	if b.closed || b.restarting {
		b.mu.Unlock()
		return errors.New("desktop bridge is unavailable")
	}
	if _, retired := b.retired[session]; retired {
		b.mu.Unlock()
		return errPageRetired
	}
	if b.session == session {
		b.seen = b.now()
		b.overdue = time.Time{}
		b.mu.Unlock()
		return nil
	}
	var generation uint64
	prefix, suffix, hasGeneration := strings.Cut(session, ":")
	if hasGeneration {
		var err error
		generation, err = strconv.ParseUint(prefix, 10, 64)
		if err != nil || generation == 0 || suffix == "" {
			b.mu.Unlock()
			return errors.New("invalid desktop page session")
		}
		if generation < b.playerGeneration || b.playerMode && generation == b.playerGeneration {
			b.mu.Unlock()
			return errors.New("desktop page generation is stale")
		}
	} else if b.playerMode || b.playerGeneration != 0 {
		b.mu.Unlock()
		return errPageRetired
	}
	if len(b.retired) >= desktopSessionLimit {
		b.mu.Unlock()
		return errors.New("desktop page session limit reached")
	}
	if hasGeneration {
		b.playerGeneration = generation
	}
	done := b.transitionSessionLocked(session, b.now())
	b.mu.Unlock()
	b.waitMounts(done)
	return nil
}

func (b *bridge) end(session, nonce string) error {
	if err := b.authorize(nonce); err != nil {
		return err
	}
	if session == "" {
		return errors.New("invalid desktop page session")
	}
	if !b.startOperation() {
		return errors.New("desktop bridge is closed")
	}
	defer b.operationWG.Done()
	b.mu.Lock()
	if b.closed || b.restarting {
		b.mu.Unlock()
		return errors.New("desktop bridge is unavailable")
	}
	if b.session != session {
		b.mu.Unlock()
		return nil
	}
	done := b.transitionSessionLocked("", time.Time{})
	b.mu.Unlock()
	b.waitMounts(done)
	return nil
}

func (b *bridge) heartbeat(session, nonce string) error {
	if err := b.authorize(nonce); err != nil {
		return err
	}
	if session == "" {
		return errors.New("invalid desktop page session")
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.closed || b.restarting {
		return errors.New("desktop bridge is closed")
	}
	if b.session != session {
		if b.session == "" && b.expiredSession == session {
			return errPageExpired
		}
		return errPageChanged
	}
	b.seen = b.now()
	b.overdue = time.Time{}
	return nil
}

func (b *bridge) release(id, nonce string) error {
	if err := b.authorize(nonce); err != nil {
		return err
	}
	b.mu.Lock()
	if b.closed || b.restarting {
		b.mu.Unlock()
		return errors.New("desktop bridge is unavailable")
	}
	server := b.mounts[id]
	delete(b.mounts, id)
	delete(b.projectRoots, id)
	session := b.session
	var drained chan struct{}
	if server != nil {
		b.releaseWG.Add(1)
		drained = make(chan struct{})
		if b.closingMounts == nil {
			b.closingMounts = make(map[string]map[chan struct{}]struct{})
		}
		if b.closingMounts[session] == nil {
			b.closingMounts[session] = make(map[chan struct{}]struct{})
		}
		b.closingMounts[session][drained] = struct{}{}
	}
	b.mu.Unlock()
	if server == nil {
		return nil
	}
	defer b.releaseWG.Done()
	err := server.Close()
	finish := func() {
		b.mu.Lock()
		delete(b.closingMounts[session], drained)
		if len(b.closingMounts[session]) == 0 {
			delete(b.closingMounts, session)
		}
		close(drained)
		b.mu.Unlock()
	}
	if draining, ok := server.(interface{ Done() <-chan struct{} }); ok {
		if done := draining.Done(); done != nil {
			go func() { <-done; finish() }()
			return err
		}
	}
	finish()
	return err
}

func (b *bridge) authorize(nonce string) error {
	if nonce == "" || nonce != b.nonce {
		return errors.New("invalid desktop bridge nonce")
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.closed || b.restarting {
		return errors.New("desktop bridge is unavailable")
	}
	return nil
}

func (b *bridge) close() {
	b.stop()
	b.waitForRestarts()
	b.waitForReleaseClosures()
	b.waitForOperations()
	b.pickerWG.Wait()
	b.waitForMountClosures()
}

func (b *bridge) waitForOperations() {
	b.operationWG.Wait()
}

func (b *bridge) waitForRestarts() {
	b.restartWG.Wait()
}

func (b *bridge) startOperation() bool {
	b.mu.Lock()
	defer b.mu.Unlock()
	if b.closed || b.restarting {
		return false
	}
	b.operationWG.Add(1)
	return true
}

func (b *bridge) stop() {
	b.closeOnce.Do(func() {
		b.mu.Lock()
		if !b.closed {
			b.closed = true
			b.transitionSessionLocked("", time.Time{})
		}
		b.closeSelectedDirsLocked()
		b.mu.Unlock()
		close(b.done)
	})
}

func (b *bridge) watch(ctx context.Context) {
	ticker := time.NewTicker(desktopSessionSweep)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			b.close()
			return
		case <-b.done:
			return
		case now := <-ticker.C:
			b.expire(now)
		}
	}
}

func (b *bridge) expire(now time.Time) {
	b.mu.Lock()
	if b.closed || b.restarting || b.session == "" || b.playerMode {
		b.mu.Unlock()
		return
	}
	if now.Sub(b.seen) < b.lease {
		b.overdue = time.Time{}
		b.mu.Unlock()
		return
	}
	if b.overdue.IsZero() {
		b.overdue = now
		b.mu.Unlock()
		return
	}
	if now.Sub(b.overdue) < b.grace {
		b.mu.Unlock()
		return
	}
	expired := b.session
	done := b.transitionSessionLocked("", time.Time{})
	b.expiredSession = expired
	b.mu.Unlock()
	b.waitMounts(done)
}

func (b *bridge) retireSessionLocked() {
	if b.session != "" {
		b.retired[b.session] = struct{}{}
	}
}

func (b *bridge) transitionSessionLocked(next string, seen time.Time) <-chan struct{} {
	b.expiredSession = ""
	closing := make([]<-chan struct{}, 0, len(b.closingMounts[b.session]))
	for done := range b.closingMounts[b.session] {
		closing = append(closing, done)
	}
	var releases []*quickTransaction
	for token, transaction := range b.quickTransactions {
		if transaction.session == b.session {
			delete(b.quickTransactions, token)
			releases = append(releases, transaction)
		}
	}
	b.retireSessionLocked()
	b.sessionRevision++
	b.session = next
	b.seen = seen
	b.overdue = time.Time{}
	mounts := b.mounts
	b.mounts = make(map[string]mountedServer)
	b.projectRoots = make(map[string]string)
	done := b.closeMountsLocked(mounts)
	if len(releases) > 0 {
		var rootDone <-chan struct{}
		if b.rootMutations != nil {
			rootDone = b.rootMutations()
		}
		go func() {
			if rootDone != nil {
				<-rootDone
			}
			if done != nil {
				<-done
			}
			for _, complete := range closing {
				<-complete
			}
			for _, mount := range mounts {
				if draining, ok := mount.(interface{ Done() <-chan struct{} }); ok {
					if complete := draining.Done(); complete != nil {
						<-complete
					}
				}
			}
			for _, transaction := range releases {
				transaction.mu.Lock()
				transaction.release()
				transaction.mu.Unlock()
			}
		}()
	}
	return done
}

func (b *bridge) closeMountsLocked(mounts map[string]mountedServer) <-chan struct{} {
	if len(mounts) == 0 {
		return nil
	}
	done := make(chan struct{})
	b.mountWG.Add(1)
	go func() {
		defer b.mountWG.Done()
		defer close(done)
		closeMounts(mounts)
	}()
	return done
}

func (b *bridge) waitMounts(done <-chan struct{}) {
	if done == nil {
		return
	}
	timer := time.NewTimer(b.closeWait)
	defer timer.Stop()
	select {
	case <-done:
	case <-timer.C:
	}
}

func (b *bridge) waitForMountClosures() {
	done := make(chan struct{})
	go func() {
		b.mountWG.Wait()
		close(done)
	}()
	b.waitMounts(done)
}

func (b *bridge) waitForReleaseClosures() {
	done := make(chan struct{})
	go func() {
		b.releaseWG.Wait()
		close(done)
	}()
	b.waitMounts(done)
}

func (b *bridge) pickDirectory(options glaze.FileDialogOptions) (string, error) {
	root, err := b.pickDir(options)
	if err != nil {
		return "", fmt.Errorf("open directory dialog: %w", err)
	}
	select {
	case <-b.done:
		return "", errors.New("desktop bridge is closed")
	default:
		return root, nil
	}
}

func closeMounts(mounts map[string]mountedServer) {
	var done sync.WaitGroup
	for _, server := range mounts {
		done.Add(1)
		go func(server mountedServer) {
			defer done.Done()
			_ = server.Close()
		}(server)
	}
	done.Wait()
}

func dialogTitle(kind string) string {
	if kind == "extension" {
		return "Select a Brera extension"
	}
	return "Select a Brera project"
}

func randomID() (string, error) {
	data := make([]byte, 32)
	if _, err := rand.Read(data); err != nil {
		return "", fmt.Errorf("random desktop token: %w", err)
	}
	return hex.EncodeToString(data), nil
}
