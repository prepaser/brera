package desktop

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net/url"
	"os"
	"path/filepath"
	"strings"

	"brera/internal/launcher"

	"github.com/crgimenes/glaze"
)

type Config struct {
	Title          string
	HTML           []byte
	Root           string
	RestartContext *RestartContext
	Reserved       []string
	Debug          bool
}

type webView interface {
	Run()
	Terminate()
	Dispatch(func())
	Destroy()
	SetTitle(string)
	SetSize(int, int, glaze.Hint)
	Navigate(string)
	Init(string)
	Bind(string, any) error
	OpenDirectory(glaze.FileDialogOptions) (string, error)
}

type webViewBinding struct {
	name  string
	value any
	label string
}

func bindOrdered(w webView, bindings []webViewBinding) error {
	for _, binding := range bindings {
		if err := w.Bind(binding.name, binding.value); err != nil {
			return fmt.Errorf("bind %s: %w", binding.label, err)
		}
	}
	return nil
}

func Run(ctx context.Context, cfg Config) error {
	return run(ctx, cfg, newWebView)
}

func run(ctx context.Context, cfg Config, newWebView func(bool) (webView, error)) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	if cfg.RestartContext != nil && (cfg.Root != "") != (cfg.RestartContext.Project.Kind == "player") {
		return errors.New("restart context does not match desktop mode")
	}
	server, err := launcher.Start(ctx, launcher.Config{
		Root:        cfg.Root,
		HTML:        cfg.HTML,
		Reserved:    cfg.Reserved,
		StaticOnly:  cfg.Root == "",
		WindowOwned: true,
	})
	if err != nil {
		return err
	}
	defer server.Close()

	w, err := newWebView(cfg.Debug)
	if err != nil {
		return fmt.Errorf("create webview: %w", err)
	}
	var desktopBridge *bridge
	defer func() { shutdownDesktop(w, desktopBridge) }()

	w.SetTitle(cfg.Title)
	w.SetSize(1280, 800, glaze.HintNone)
	w.SetSize(800, 600, glaze.HintMin)
	origin, err := serverOrigin(server.URL())
	if err != nil {
		return err
	}
	desktopBridge, err = newBridge(ctx, origin, nil, w.OpenDirectory)
	if err != nil {
		return err
	}
	desktopBridge.terminate = func() { w.Dispatch(w.Terminate) }
	desktopBridge.playerMode = cfg.Root != ""
	if desktopBridge.playerMode {
		desktopBridge.rootMutations = server.MutationBarrier
	}
	if cfg.RestartContext != nil && len(cfg.RestartContext.directories) != 0 {
		desktopBridge.restartPaths = make(map[string]string, len(cfg.RestartContext.directories))
		for _, entry := range cfg.RestartContext.directories {
			desktopBridge.restartPaths[entry.Identity] = entry.Path
		}
	}
	desktopBridge.restart = func(restartContext RestartContext) error {
		data, err := marshalRestartContext(restartContext)
		if err != nil {
			return err
		}
		return relaunch(data, restartContext)
	}
	if err := bindOrdered(w, []webViewBinding{
		{name: "breraDesktopReadSettings", value: desktopBridge.readSettings, label: "settings reader"},
		{name: "breraDesktopBeginSettingsWriter", value: desktopBridge.beginSettingsWriter, label: "settings writer session"},
		{name: "breraDesktopWriteSettings", value: desktopBridge.writeSettings, label: "settings writer"},
		{name: "breraDesktopCompareSettings", value: desktopBridge.compareSettings, label: "settings compare-and-write"},
		{name: "breraDesktopListExtensions", value: desktopBridge.listExtensions, label: "extension library list"},
		{name: "breraDesktopReadExtension", value: desktopBridge.readExtension, label: "extension library reader"},
		{name: "breraDesktopInstallExtension", value: desktopBridge.installExtension, label: "extension library installer"},
		{name: "breraDesktopRemoveExtension", value: desktopBridge.removeExtension, label: "extension library remover"},
		{name: "breraDesktopRemoveDamagedExtension", value: desktopBridge.removeDamagedExtension, label: "damaged extension remover"},
		{name: "breraDesktopTryLockQuickSave", value: desktopBridge.tryLockQuickSave, label: "quick-save transaction lock"},
		{name: "breraDesktopUnlockQuickSave", value: desktopBridge.unlockQuickSave, label: "quick-save transaction unlock"},
		{name: "breraDesktopCheckQuickSaveLock", value: desktopBridge.checkQuickSaveLock, label: "quick-save transaction ownership"},
		{name: "breraDesktopReadQuickSave", value: desktopBridge.readQuickSave, label: "quick-save reader"},
		{name: "breraDesktopWriteQuickSave", value: desktopBridge.writeQuickSave, label: "quick-save writer"},
		{name: "breraDesktopQuickSaveAuthoritative", value: desktopBridge.quickSaveAuthoritative, label: "quick-save authority"},
		{name: "breraDesktopClearQuickSaveAuthority", value: desktopBridge.clearQuickSaveAuthority, label: "quick-save authority clear"},
		{name: "breraDesktopFinalizeQuickSave", value: desktopBridge.finalizeQuickSave, label: "quick-save finalizer"},
		{name: "breraDesktopDiscardQuickSaveJournal", value: desktopBridge.discardQuickSaveJournal, label: "quick-save journal discard"},
		{name: "breraDesktopReadQuickSaveJournal", value: desktopBridge.readQuickSaveJournal, label: "quick-save journal reader"},
		{name: "breraDesktopWriteQuickSaveJournal", value: desktopBridge.writeQuickSaveJournal, label: "quick-save journal writer"},
		{name: "breraDesktopQuit", value: desktopBridge.quit, label: "desktop quit"},
		{name: "breraDesktopRestart", value: desktopBridge.restartProcess, label: "desktop restart"},
		{name: "breraDesktopGetMemoryUsage", value: desktopBridge.getMemoryUsage, label: "desktop memory usage"},
		{name: "breraDesktopBeginPage", value: desktopBridge.begin, label: "desktop page start"},
		{name: "breraDesktopEndPage", value: desktopBridge.end, label: "desktop page end"},
	}); err != nil {
		return err
	}
	if cfg.Root == "" {
		if err := bindOrdered(w, []webViewBinding{
			{name: "breraDesktopPickDirectory", value: desktopBridge.pick, label: "directory picker"},
			{name: "breraDesktopOpenGame", value: desktopBridge.openGame, label: "game directory opener"},
			{name: "breraDesktopReopenDirectory", value: desktopBridge.reopen, label: "remembered directory opener"},
			{name: "breraDesktopReleaseMount", value: desktopBridge.release, label: "mount release"},
			{name: "breraDesktopHeartbeat", value: desktopBridge.heartbeat, label: "desktop page heartbeat"},
		}); err != nil {
			return err
		}
		init, err := restartContextInit(cfg.RestartContext)
		if err != nil {
			return err
		}
		w.Init(fmt.Sprintf(
			`if(globalThis.location.origin===%q){globalThis.__BRERA_DESKTOP__=true;globalThis.__BRERA_DESKTOP_NONCE__=%q;const p="brera.appGeneration:",n=Number(globalThis.name.startsWith(p)?globalThis.name.slice(p.length):0)+1;globalThis.name=p+n;globalThis.__BRERA_DESKTOP_PAGE_ID__=String(n)+":"+crypto.randomUUID();%s}`,
			origin,
			desktopBridge.nonce,
			init,
		))
	} else {
		init, err := restartContextInit(cfg.RestartContext)
		if err != nil {
			return err
		}
		root := playerDirectoryIdentity(cfg.Root, server.RootInfo, desktopBridge.directories)
		aliases, err := json.Marshal(root.Aliases)
		if err != nil {
			return err
		}
		ambiguousAliases, err := json.Marshal(root.AmbiguousAliases)
		if err != nil {
			return err
		}
		w.Init(fmt.Sprintf(
			`if(globalThis.location.origin===%q){globalThis.__BRERA_DESKTOP_NONCE__=%q;globalThis.__BRERA_NATIVE_ROOT_ID__=%q;globalThis.__BRERA_NATIVE_ROOT_CANONICAL__=%q;globalThis.__BRERA_NATIVE_ROOT_ALIASES__=%s;globalThis.__BRERA_NATIVE_ROOT_AMBIGUOUS_ALIASES__=%s;globalThis.__BRERA_NATIVE_ROOT_WARNING__=%q;const p="brera.playerGeneration:",n=Number(globalThis.name.startsWith(p)?globalThis.name.slice(p.length):0)+1;globalThis.name=p+n;globalThis.__BRERA_DESKTOP_PAGE_ID__=String(n)+":"+crypto.randomUUID();%s}`,
			origin,
			desktopBridge.nonce,
			root.Identity,
			root.Canonical,
			aliases,
			ambiguousAliases,
			root.Warning,
			init,
		))
	}
	w.Navigate(server.URL())

	if err := ctx.Err(); err != nil {
		return err
	}
	runWebView(ctx, w)
	return nil
}

func playerDirectoryIdentity(root string, rootInfo func() (os.FileInfo, error), registry *directoryRegistry) directoryMount {
	mount := directoryMount{Identity: stableDirectoryIdentity(root), Aliases: []string{}}
	path, err := filepath.Abs(root)
	if err != nil || registry == nil {
		return mount
	}
	path, err = filepath.EvalSymlinks(path)
	if err != nil {
		return mount
	}
	file, err := openTrackedDirectory(path)
	if err != nil {
		return mount
	}
	defer file.Close()
	selected, err := file.Stat()
	if err != nil || !selected.IsDir() {
		return mount
	}
	served, err := rootInfo()
	if err != nil || !os.SameFile(selected, served) {
		return mount
	}
	canonical, aliases, ambiguous, err := registry.verifiedAliases(mount.Identity, path, file)
	if err != nil {
		mount.Warning = "Directory alias history is unavailable; Quick Saves may be separated."
		return mount
	}
	mount.Canonical = canonical
	mount.Aliases = aliases
	mount.AmbiguousAliases = ambiguous
	if mount.Aliases == nil {
		mount.Aliases = []string{}
	}
	return mount
}

func restartContextInit(context *RestartContext) (string, error) {
	if context == nil {
		return "", nil
	}
	data, err := marshalRestartContext(*context)
	if err != nil {
		return "", err
	}
	return fmt.Sprintf("globalThis.__BRERA_RESTART_CONTEXT__=Object.freeze(%s);", data), nil
}

func shutdownDesktop(w webView, b *bridge) {
	if b != nil {
		b.stop()
		b.waitForReleaseClosures()
		b.waitForOperations()
		b.waitForRestarts()
	}
	w.Destroy()
	if b != nil {
		b.close()
	}
}

func runWebView(ctx context.Context, w webView) {
	done := make(chan struct{})
	stopped := make(chan struct{})
	ready := make(chan struct{})
	w.Dispatch(func() { close(ready) })
	go func() {
		defer close(stopped)
		select {
		case <-ctx.Done():
			select {
			case <-ready:
				w.Terminate()
			case <-done:
			}
		case <-done:
		}
	}()
	w.Run()
	close(done)
	<-stopped
}

func serverOrigin(raw string) (string, error) {
	u, err := url.Parse(raw)
	if err != nil || u.Scheme == "" || u.Host == "" {
		return "", errors.New("invalid desktop server URL")
	}
	return u.Scheme + "://" + u.Host, nil
}

func directoryURL(raw string) string {
	return strings.TrimSuffix(raw, "player.html")
}
