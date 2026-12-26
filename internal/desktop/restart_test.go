package desktop

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

func TestDecodeRestartContext(t *testing.T) {
	valid := `{"project":{"kind":"url","name":"game","url":"https://example.test/game/"},"extension":null,"restarted":true}`
	context, err := decodeRestartContext(valid)
	if err != nil || context.Project.Kind != "url" || !context.Restarted {
		t.Fatalf("decoded context = %#v, %v", context, err)
	}
	for _, value := range []string{
		`{"project":{"kind":"url","name":"game","url":"file:///tmp/game"},"extension":null,"restarted":true}`,
		`{"project":{"kind":"desktop","name":"game","identity":"/tmp/game"},"extension":null,"restarted":true}`,
		`{"project":{"kind":"player"},"extension":{"kind":"player"},"restarted":true}`,
		`{"project":{"kind":"library","name":"Installed extensions"},"extension":null,"restarted":true}`,
		`{"project":{"kind":"player"},"extension":{"kind":"library","name":"Installed extensions","identity":"other"},"restarted":true}`,
		`{"project":{"kind":"player"},"extension":{"kind":"library","name":"Installed extensions","url":"https://example.test/"},"restarted":true}`,
		`{"project":{"kind":"player"},"extension":{"kind":"library","name":"Other"},"restarted":true}`,
		`{"project":{"kind":"url","name":"game","url":"https://example.test/"},"extension":null,"restarted":false}`,
		valid + ` {}`,
		`{"project":{"kind":"url","name":"game","url":"https://example.test/"},"extension":null,"restarted":true,"path":"/tmp/game"}`,
	} {
		if _, err := decodeRestartContext(value); err == nil {
			t.Errorf("accepted invalid restart context %s", value)
		}
	}
}

func TestRestartPackagesRoundTrip(t *testing.T) {
	for _, packages := range [][]RestartPackage{
		{},
		{{Path: "group/a", ID: "a", Priority: -3}},
	} {
		context := RestartContext{
			Project:   RestartSource{Kind: "url", Name: "game", URL: "https://example.test/game/"},
			Extension: &RestartSource{Kind: "url", Name: "extensions", URL: "https://example.test/extensions/", Packages: &packages},
		}
		data, err := marshalRestartContext(context)
		if err != nil {
			t.Fatal(err)
		}
		result, err := decodeRestartContext(string(data))
		if err != nil || result.Extension == nil || result.Extension.Packages == nil || !slices.Equal(*result.Extension.Packages, packages) {
			t.Fatalf("packages did not survive restart: %#v, %v", result, err)
		}
	}
}

func TestRestartMultipleExtensions(t *testing.T) {
	project := t.TempDir()
	first := t.TempDir()
	second := t.TempDir()
	context := RestartContext{
		Project: RestartSource{Kind: "desktop", Name: "game", Identity: stableDirectoryIdentity(project)},
		Extensions: []RestartSource{
			{Kind: "desktop", Name: "first", Identity: stableDirectoryIdentity(first)},
			{Kind: "url", Name: "remote", URL: "https://example.test/"},
			{Kind: "desktop", Name: "second", Identity: stableDirectoryIdentity(second)},
		},
		directories: []directoryRegistryEntry{
			{Identity: stableDirectoryIdentity(project), Path: project},
			{Identity: stableDirectoryIdentity(first), Path: first},
			{Identity: stableDirectoryIdentity(second), Path: second},
		},
	}
	data, err := marshalRestartContext(context)
	if err != nil {
		t.Fatal(err)
	}
	if bytes.Contains(data, []byte(project)) || bytes.Contains(data, []byte(first)) || bytes.Contains(data, []byte(second)) {
		t.Fatal("restart context exposed a local directory")
	}
	env := restartEnvironment([]string{strings.ToLower(restartExtensionPathsEnv) + "=stale"}, data, context)
	for _, entry := range env {
		name, value, _ := strings.Cut(entry, "=")
		t.Setenv(name, value)
	}
	got, err := ConsumeRestartContext()
	if err != nil || got == nil || len(got.Extensions) != 3 || len(got.directories) != 3 {
		t.Fatalf("restart context = %#v, %v", got, err)
	}
	if _, present := os.LookupEnv(restartExtensionPathsEnv); present {
		t.Fatal("restart extension paths remained in the process environment")
	}
	for _, directory := range context.directories {
		if !slices.Contains(got.directories, directory) {
			t.Fatalf("directory %q was not retained", directory.Path)
		}
	}
	context.Extension = &RestartSource{Kind: "library", Name: "Installed extensions"}
	if _, err := marshalRestartContext(context); err == nil {
		t.Fatal("accepted both extension forms")
	}
	if _, err := decodeRestartContext(`{"project":{"kind":"player"},"extension":{"kind":"library","name":"Installed extensions"},"extensions":[{"kind":"library","name":"Installed extensions"}],"restarted":true}`); err == nil {
		t.Fatal("accepted both extension forms on decode")
	}
	if _, err := decodeRestartContext(`{"project":{"kind":"player"},"extension":null,"extensions":[{"kind":"desktop","name":"bad","identity":"/bad"}],"restarted":true}`); err == nil {
		t.Fatal("accepted invalid extension in array")
	}
}

func TestBridgeRestartMultipleExtensions(t *testing.T) {
	first := t.TempDir()
	second := t.TempDir()
	b, _ := testBridge(t, t.TempDir())
	beginPage(t, b, "page-one")
	if err := b.directories.remember(stableDirectoryIdentity(first), first); err != nil {
		t.Fatal(err)
	}
	b.directories.pending = append(b.directories.pending, directoryRegistryEntry{Identity: stableDirectoryIdentity(second), Path: second})
	context := RestartContext{
		Project: RestartSource{Kind: "url", Name: "game", URL: "https://example.test/"},
		Extensions: []RestartSource{
			{Kind: "desktop", Name: "first", Identity: stableDirectoryIdentity(first)},
			{Kind: "desktop", Name: "second", Identity: stableDirectoryIdentity(second)},
		},
	}
	raw, err := marshalRestartContext(context)
	if err != nil {
		t.Fatal(err)
	}
	var got RestartContext
	b.restart = func(context RestartContext) error { got = context; return nil }
	b.terminate = func() {}
	if err := b.restartProcess(string(raw), b.nonce, "page-one"); err != nil {
		t.Fatal(err)
	}
	if len(got.Extensions) != 2 || len(got.directories) != 2 {
		t.Fatalf("bridge restart context = %#v", got)
	}
	if path, ok := newDirectoryRegistry(b.directories.path).resolve(stableDirectoryIdentity(second)); !ok || path != second {
		t.Fatal("pending extension was not persisted for restart")
	}
}

func TestConsumeRestartRejectsInvalidExtensionPaths(t *testing.T) {
	context := RestartContext{
		Project: RestartSource{Kind: "player"},
		Extensions: []RestartSource{
			{Kind: "desktop", Name: "local", Identity: stableDirectoryIdentity(t.TempDir())},
			{Kind: "url", Name: "remote", URL: "https://example.test/"},
		},
	}
	raw, err := marshalRestartContext(context)
	if err != nil {
		t.Fatal(err)
	}
	for _, value := range []string{`null`, `{}`, `["only-one"]`, `["","/tmp/remote"]`} {
		t.Setenv(restartContextEnv, string(raw))
		t.Setenv(restartExtensionPathsEnv, value)
		if _, err := ConsumeRestartContext(); err == nil {
			t.Errorf("accepted invalid extension paths %s", value)
		}
		if _, ok := os.LookupEnv(restartExtensionPathsEnv); ok {
			t.Fatal("invalid extension paths remained in the environment")
		}
	}
}

func TestRestartContextInstalledLibrary(t *testing.T) {
	context := RestartContext{
		Project:   RestartSource{Kind: "player"},
		Extension: &RestartSource{Kind: "library", Name: "Installed extensions"},
	}
	data, err := marshalRestartContext(context)
	if err != nil {
		t.Fatal(err)
	}
	var launched *exec.Cmd
	if err := startRestartProcess(data, context, "/opt/brera", nil, []string{"PATH=/bin"}, func(cmd *exec.Cmd) error {
		launched = cmd
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	var raw string
	for _, entry := range launched.Env {
		if value, ok := strings.CutPrefix(entry, restartContextEnv+"="); ok {
			raw = value
		}
		if strings.HasPrefix(entry, restartExtensionPathEnv+"=") {
			t.Fatalf("library handoff included a directory: %s", entry)
		}
	}
	t.Setenv(restartContextEnv, raw)
	got, err := ConsumeRestartContext()
	if err != nil || got == nil || got.Extension == nil || *got.Extension != *context.Extension {
		t.Fatalf("restart context = %#v, %v", got, err)
	}
}

func TestBridgeRestartInstalledLibrary(t *testing.T) {
	b, _ := testBridge(t, t.TempDir())
	beginPage(t, b, "page-one")
	var received *RestartContext
	b.restart = func(context RestartContext) error {
		received = &context
		return nil
	}
	b.terminate = func() {}
	request := `{"project":{"kind":"url","name":"game","url":"https://example.test/"},"extension":{"kind":"library","name":"Installed extensions"},"restarted":true}`
	if err := b.restartProcess(request, b.nonce, "page-one"); err != nil {
		t.Fatal(err)
	}
	if received == nil || received.Extension == nil || received.Extension.Kind != "library" || len(received.directories) != 0 {
		t.Fatalf("bridge restart context = %#v", received)
	}
}

func TestRestartSourceNameLengthUsesUTF16CodeUnits(t *testing.T) {
	for _, name := range []string{strings.Repeat("한", 100), strings.Repeat("😀", 100)} {
		context := RestartContext{
			Project:   RestartSource{Kind: "url", Name: name, URL: "https://example.test/"},
			Restarted: true,
		}
		if _, err := marshalRestartContext(context); err != nil {
			t.Errorf("rejected valid multi-byte name: %v", err)
		}
	}
	for _, name := range []string{strings.Repeat("한", 201), strings.Repeat("😀", 101)} {
		context := RestartContext{
			Project:   RestartSource{Kind: "url", Name: name, URL: "https://example.test/"},
			Restarted: true,
		}
		if _, err := marshalRestartContext(context); err == nil {
			t.Error("accepted name exceeding the UTF-16 length limit")
		}
	}
}

func TestConsumeRestartContextUnsetsEnvironment(t *testing.T) {
	value := `{"project":{"kind":"player"},"extension":null,"restarted":true}`
	t.Setenv(restartContextEnv, value)
	context, err := ConsumeRestartContext()
	if err != nil || context.Project.Kind != "player" {
		t.Fatalf("consume context = %#v, %v", context, err)
	}
	if _, ok := os.LookupEnv(restartContextEnv); ok {
		t.Fatal("restart context remained in the process environment")
	}
}

func TestConsumeInvalidRestartContextStillUnsetsEnvironment(t *testing.T) {
	t.Setenv(restartContextEnv, "invalid")
	t.Setenv(restartProjectPathEnv, "private-project")
	t.Setenv(restartExtensionPathEnv, "private-extension")
	if _, err := ConsumeRestartContext(); err == nil {
		t.Fatal("accepted invalid restart context")
	}
	for _, name := range []string{restartContextEnv, restartProjectPathEnv, restartExtensionPathEnv} {
		if _, ok := os.LookupEnv(name); ok {
			t.Fatalf("invalid restart data remained in the process environment: %s", name)
		}
	}
}

func TestConsumeRestartContextIgnoresMismatchedDirectory(t *testing.T) {
	project := t.TempDir()
	other := t.TempDir()
	context := RestartContext{
		Project:   RestartSource{Kind: "desktop", Name: "game", Identity: stableDirectoryIdentity(project)},
		Restarted: true,
	}
	data, err := marshalRestartContext(context)
	if err != nil {
		t.Fatal(err)
	}
	t.Setenv(restartContextEnv, string(data))
	t.Setenv(restartProjectPathEnv, other)
	consumed, err := ConsumeRestartContext()
	if err != nil || consumed == nil || len(consumed.directories) != 0 {
		t.Fatalf("mismatched path should leave the restart selection recoverable: %#v, %v", consumed, err)
	}
	if _, ok := os.LookupEnv(restartProjectPathEnv); ok {
		t.Fatal("invalid restart path remained in the environment")
	}
}

func TestConsumeRestartContextRetainsMissingDirectoryForReopen(t *testing.T) {
	parent := t.TempDir()
	project := filepath.Join(parent, "game")
	if err := os.Mkdir(project, 0o700); err != nil {
		t.Fatal(err)
	}
	context := RestartContext{
		Project:   RestartSource{Kind: "desktop", Name: "game", Identity: stableDirectoryIdentity(project)},
		Restarted: true,
	}
	data, err := marshalRestartContext(context)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Remove(project); err != nil {
		t.Fatal(err)
	}
	t.Setenv(restartContextEnv, string(data))
	t.Setenv(restartProjectPathEnv, project)
	consumed, err := ConsumeRestartContext()
	if err != nil || len(consumed.directories) != 1 {
		t.Fatalf("consume context with missing project: %#v, %v", consumed, err)
	}
	if validReopenDirectory(consumed.Project.Identity, consumed.directories[0].Path) {
		t.Fatal("accepted a missing project directory for reopening")
	}
}

func TestStartRestartProcessPreservesArgumentsAndReplacesContext(t *testing.T) {
	context := []byte(`{"project":{"kind":"player"},"extension":null,"restarted":true}`)
	environ := []string{"PATH=/bin", restartContextEnv + "=old", "brera_restart_context=older", "LANG=C"}
	err := startRestartProcess(context, RestartContext{}, "/opt/brera", []string{"--debug", "a b"}, environ, func(cmd *exec.Cmd) error {
		if cmd.Path != "/opt/brera" || strings.Join(cmd.Args, "\x00") != "/opt/brera\x00--debug\x00a b" {
			t.Fatalf("command = %q %#v", cmd.Path, cmd.Args)
		}
		if strings.Join(cmd.Env, "\x00") != strings.Join([]string{"PATH=/bin", "LANG=C", restartContextEnv + "=" + string(context)}, "\x00") {
			t.Fatalf("environment = %#v", cmd.Env)
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
}

func TestStartRestartProcessDoesNotReportFailedStartAsSuccess(t *testing.T) {
	want := errors.New("spawn rejected")
	err := startRestartProcess([]byte("{}"), RestartContext{}, "/opt/brera", nil, nil, func(*exec.Cmd) error { return want })
	if !errors.Is(err, want) {
		t.Fatalf("start error = %v", err)
	}
}

func TestStartRestartProcessPassesPrivateDirectories(t *testing.T) {
	const childEnv = "BRERA_TEST_RESTART_HANDOFF"
	if os.Getenv(childEnv) == "1" {
		context, err := ConsumeRestartContext()
		if err != nil || len(context.directories) != 2 {
			t.Fatalf("consume child restart context: %#v, %v", context, err)
		}
		for _, name := range []string{restartContextEnv, restartProjectPathEnv, restartExtensionPathEnv} {
			if _, ok := os.LookupEnv(name); ok {
				t.Fatalf("child environment retained %s", name)
			}
		}
		return
	}
	project := t.TempDir()
	extension := t.TempDir()
	context := RestartContext{
		Project:   RestartSource{Kind: "desktop", Name: "project", Identity: stableDirectoryIdentity(project)},
		Extension: &RestartSource{Kind: "desktop", Name: "extension", Identity: stableDirectoryIdentity(extension)},
		Restarted: true,
	}
	context.directories = []directoryRegistryEntry{
		{Identity: context.Project.Identity, Path: project},
		{Identity: context.Extension.Identity, Path: extension},
	}
	data, err := marshalRestartContext(context)
	if err != nil {
		t.Fatal(err)
	}
	var output bytes.Buffer
	environ := append(os.Environ(), childEnv+"=1")
	err = startRestartProcess(data, context, os.Args[0], []string{"-test.run=^TestStartRestartProcessPassesPrivateDirectories$"}, environ, func(cmd *exec.Cmd) error {
		cmd.Stdout = &output
		cmd.Stderr = &output
		return cmd.Run()
	})
	if err != nil {
		t.Fatalf("child restart handoff: %v\n%s", err, output.String())
	}
}

func TestRestartWithRetargetedDirectoryReachesChild(t *testing.T) {
	const childEnv = "BRERA_TEST_RETARGETED_RESTART"
	if os.Getenv(childEnv) == "1" {
		context, err := ConsumeRestartContext()
		if err != nil || context == nil || len(context.directories) != 0 {
			t.Fatalf("retargeted restart context: %#v, %v", context, err)
		}
		return
	}
	root := t.TempDir()
	project := filepath.Join(root, "project")
	alternate := filepath.Join(root, "alternate")
	for _, path := range []string{project, alternate} {
		if err := os.Mkdir(path, 0o700); err != nil {
			t.Fatal(err)
		}
	}
	identity := stableDirectoryIdentity(project)
	context := RestartContext{
		Project:     RestartSource{Kind: "desktop", Name: "project", Identity: identity},
		Restarted:   true,
		directories: []directoryRegistryEntry{{Identity: identity, Path: project}},
	}
	data, err := marshalRestartContext(context)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(project, filepath.Join(root, "old-project")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(alternate, project); err != nil {
		t.Skipf("symlink unavailable: %v", err)
	}
	child, _ := testBridge(t, project)
	child.directories = newDirectoryRegistry("")
	child.directories.entries = context.directories
	beginPage(t, child, "page-one")
	if _, err := child.reopen("project", child.nonce, "page-one", identity); err == nil {
		t.Fatal("reopened a retargeted directory")
	}
	var output bytes.Buffer
	err = startRestartProcess(data, context, os.Args[0], []string{"-test.run=^TestRestartWithRetargetedDirectoryReachesChild$"}, append(os.Environ(), childEnv+"=1"), func(cmd *exec.Cmd) error {
		cmd.Stdout = &output
		cmd.Stderr = &output
		return cmd.Run()
	})
	if err != nil {
		t.Fatalf("child could not consume retargeted handoff: %v\n%s", err, output.String())
	}
}

func TestBridgeRestartValidatesSessionAndDirectory(t *testing.T) {
	root := t.TempDir()
	b, _ := testBridge(t, root)
	beginPage(t, b, "page-one")
	identity := stableDirectoryIdentity(root)
	if err := b.directories.remember(identity, root); err != nil {
		t.Fatal(err)
	}
	var started, terminated atomic.Int32
	b.restart = func(context RestartContext) error {
		started.Add(1)
		if !context.Restarted || context.Project.Identity != identity {
			t.Errorf("restart context = %#v", context)
		}
		return nil
	}
	b.terminate = func() { terminated.Add(1) }
	request, err := json.Marshal(RestartContext{Project: RestartSource{Kind: "desktop", Name: "game", Identity: identity}, Restarted: true})
	if err != nil {
		t.Fatal(err)
	}
	if err := b.restartProcess(string(request), "wrong", "page-one"); err == nil {
		t.Fatal("accepted invalid nonce")
	}
	if err := b.restartProcess(string(request), b.nonce, "stale-page"); err == nil {
		t.Fatal("accepted stale page")
	}
	forged, _ := json.Marshal(RestartContext{Project: RestartSource{Kind: "desktop", Name: "game", Identity: "native-path:forged"}, Restarted: true})
	if err := b.restartProcess(string(forged), b.nonce, "page-one"); err == nil {
		t.Fatal("accepted unknown desktop directory")
	}
	if started.Load() != 0 || terminated.Load() != 0 {
		t.Fatalf("invalid restart started=%d terminated=%d", started.Load(), terminated.Load())
	}
	if err := b.restartProcess(string(request), b.nonce, "page-one"); err != nil {
		t.Fatal(err)
	}
	if started.Load() != 1 || terminated.Load() != 1 {
		t.Fatalf("successful restart started=%d terminated=%d", started.Load(), terminated.Load())
	}
}

func TestRestartRejectsReplacedSelectedDirectory(t *testing.T) {
	parent := t.TempDir()
	root := filepath.Join(parent, "project")
	if err := os.Mkdir(root, 0o700); err != nil {
		t.Fatal(err)
	}
	b, _ := testBridge(t, root)
	beginPage(t, b, "page-one")
	identity := stableDirectoryIdentity(root)
	if err := b.directories.remember(identity, root); err != nil {
		t.Fatal(err)
	}
	file, err := openTrackedDirectory(root)
	if err != nil {
		t.Fatal(err)
	}
	b.selectedDirs = append(b.selectedDirs, trackedDirectory{identity: identity, file: file})
	if err := os.Rename(root, filepath.Join(parent, "old")); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(root, 0o700); err != nil {
		t.Fatal(err)
	}
	var started atomic.Bool
	b.restart = func(RestartContext) error { started.Store(true); return nil }
	b.terminate = func() {}
	request, err := json.Marshal(RestartContext{Project: RestartSource{Kind: "desktop", Name: "game", Identity: identity}})
	if err != nil {
		t.Fatal(err)
	}
	if err := b.restartProcess(string(request), b.nonce, "page-one"); err == nil || started.Load() {
		t.Fatal("restarted into a replacement directory")
	}
}

func TestBridgeRestartFailureLeavesCurrentSessionRunning(t *testing.T) {
	b, _ := testBridge(t, t.TempDir())
	beginPage(t, b, "page-one")
	var attempts, terminated atomic.Int32
	b.restart = func(RestartContext) error {
		if attempts.Add(1) == 1 {
			return errors.New("spawn rejected")
		}
		return nil
	}
	b.terminate = func() { terminated.Add(1) }
	request := `{"project":{"kind":"url","name":"game","url":"https://example.test/"},"extension":null,"restarted":true}`
	if err := b.restartProcess(request, b.nonce, "page-one"); err == nil {
		t.Fatal("failed process start was accepted")
	}
	b.mu.Lock()
	restarting := b.restarting
	b.mu.Unlock()
	if restarting || terminated.Load() != 0 {
		t.Fatalf("failure changed bridge state restarting=%v terminated=%d", restarting, terminated.Load())
	}
	if err := b.restartProcess(request, b.nonce, "page-one"); err != nil {
		t.Fatal(err)
	}
	if attempts.Load() != 2 || terminated.Load() != 1 {
		t.Fatalf("retry attempts=%d terminated=%d", attempts.Load(), terminated.Load())
	}
}

func TestBridgeRestartWaitsForInFlightOperations(t *testing.T) {
	b, _ := testBridge(t, t.TempDir())
	beginPage(t, b, "page-one")
	if !b.startOperation() {
		t.Fatal("operation did not start")
	}
	var started atomic.Bool
	b.restart = func(RestartContext) error { started.Store(true); return nil }
	b.terminate = func() {}
	request := `{"project":{"kind":"url","name":"game","url":"https://example.test/"},"extension":null,"restarted":true}`
	done := make(chan error, 1)
	go func() { done <- b.restartProcess(request, b.nonce, "page-one") }()
	waitFor(t, func() bool {
		b.mu.Lock()
		defer b.mu.Unlock()
		return b.restarting
	})
	if started.Load() {
		t.Fatal("spawn started before the in-flight operation drained")
	}
	b.operationWG.Done()
	select {
	case err := <-done:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(time.Second):
		t.Fatal("restart did not resume after operation drained")
	}
	if !started.Load() {
		t.Fatal("restart process did not start")
	}
}

func TestShutdownBeforeRestartCommitPreventsSpawn(t *testing.T) {
	b, _ := testBridge(t, t.TempDir())
	beginPage(t, b, "page-one")
	if !b.startOperation() {
		t.Fatal("operation did not start")
	}
	var started, terminated atomic.Int32
	b.restart = func(RestartContext) error { started.Add(1); return nil }
	b.terminate = func() { terminated.Add(1) }
	request := `{"project":{"kind":"url","name":"game","url":"https://example.test/"},"extension":null,"restarted":true}`
	restartDone := make(chan error, 1)
	go func() { restartDone <- b.restartProcess(request, b.nonce, "page-one") }()
	waitFor(t, func() bool {
		b.mu.Lock()
		defer b.mu.Unlock()
		return b.restarting
	})
	w := newTestWebView()
	shutdownDone := make(chan struct{})
	go func() {
		shutdownDesktop(w, b)
		close(shutdownDone)
	}()
	waitFor(t, func() bool {
		b.mu.Lock()
		defer b.mu.Unlock()
		return b.closed
	})
	select {
	case <-w.destroyed:
		t.Fatal("shutdown destroyed the webview before restart drain completed")
	case <-time.After(20 * time.Millisecond):
	}
	b.operationWG.Done()
	select {
	case err := <-restartDone:
		if err == nil {
			t.Fatal("restart succeeded after shutdown closed the bridge")
		}
	case <-time.After(time.Second):
		t.Fatal("restart did not finish after the operation drained")
	}
	select {
	case <-shutdownDone:
	case <-time.After(time.Second):
		t.Fatal("shutdown did not finish after the restart unwound")
	}
	if started.Load() != 0 || terminated.Load() != 0 {
		t.Fatalf("shutdown race spawned=%d terminated=%d", started.Load(), terminated.Load())
	}
}

func TestShutdownWaitsForCommittedRestartBeforeDestroy(t *testing.T) {
	b, _ := testBridge(t, t.TempDir())
	beginPage(t, b, "page-one")
	started := make(chan struct{})
	allowSpawnToFinish := make(chan struct{})
	var terminated atomic.Int32
	b.restart = func(RestartContext) error {
		close(started)
		<-allowSpawnToFinish
		return nil
	}
	b.terminate = func() { terminated.Add(1) }
	request := `{"project":{"kind":"url","name":"game","url":"https://example.test/"},"extension":null,"restarted":true}`
	restartDone := make(chan error, 1)
	go func() { restartDone <- b.restartProcess(request, b.nonce, "page-one") }()
	select {
	case <-started:
	case <-time.After(time.Second):
		t.Fatal("restart did not reach the committed spawn step")
	}
	w := newTestWebView()
	shutdownDone := make(chan struct{})
	go func() {
		shutdownDesktop(w, b)
		close(shutdownDone)
	}()
	waitFor(t, func() bool {
		b.mu.Lock()
		defer b.mu.Unlock()
		return b.closed
	})
	select {
	case <-w.destroyed:
		t.Fatal("shutdown destroyed the webview while restart was committed")
	case <-time.After(20 * time.Millisecond):
	}
	close(allowSpawnToFinish)
	select {
	case err := <-restartDone:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(time.Second):
		t.Fatal("committed restart did not finish")
	}
	select {
	case <-shutdownDone:
	case <-time.After(time.Second):
		t.Fatal("shutdown did not wait for committed restart")
	}
	if terminated.Load() != 1 {
		t.Fatalf("terminate count = %d", terminated.Load())
	}
}

func TestBridgeRestartRequiresPlayerProjectForPlayerMode(t *testing.T) {
	b, _ := testBridge(t, t.TempDir())
	b.playerMode = true
	beginPage(t, b, "1:player-page")
	var started, terminated atomic.Int32
	b.restart = func(context RestartContext) error {
		if context.Project.Kind != "player" {
			t.Errorf("project = %#v", context.Project)
		}
		started.Add(1)
		return nil
	}
	b.terminate = func() { terminated.Add(1) }
	request := `{"project":{"kind":"url","name":"game","url":"https://example.test/"},"extension":null,"restarted":true}`
	if err := b.restartProcess(request, b.nonce, "page-one"); err == nil {
		t.Fatal("accepted app project in player mode")
	}
	if started.Load() != 0 || terminated.Load() != 0 {
		t.Fatal("mismatched project triggered restart")
	}
	playerRequest := `{"project":{"kind":"player"},"extension":null,"restarted":true}`
	if err := b.restartProcess(playerRequest, b.nonce, "1:stale-page"); err == nil {
		t.Fatal("accepted stale player page")
	}
	if err := b.restartProcess(playerRequest, b.nonce, "1:player-page"); err != nil {
		t.Fatalf("player restart: %v", err)
	}
	if started.Load() != 1 || terminated.Load() != 1 {
		t.Fatalf("player restart started=%d terminated=%d", started.Load(), terminated.Load())
	}
}

func TestRestartContextInitEscapesJSONAsLiteral(t *testing.T) {
	context := &RestartContext{Project: RestartSource{Kind: "url", Name: "<game>", URL: "https://example.test/?q=%E2%80%A8"}, Restarted: true}
	init, err := restartContextInit(context)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(init, `globalThis.__BRERA_RESTART_CONTEXT__=Object.freeze({`) || strings.Contains(init, "<game>") {
		t.Fatalf("restart init script = %s", init)
	}
}

func TestRestartContextDirectoryIdentityRequiresRegisteredPath(t *testing.T) {
	root := filepath.Join(t.TempDir(), "game")
	if err := os.Mkdir(root, 0o700); err != nil {
		t.Fatal(err)
	}
	b, _ := testBridge(t, root)
	beginPage(t, b, "page-one")
	request, _ := json.Marshal(RestartContext{Project: RestartSource{Kind: "desktop", Name: "game", Identity: stableDirectoryIdentity(root)}, Restarted: true})
	b.restart = func(RestartContext) error { return nil }
	if err := b.restartProcess(string(request), b.nonce, "page-one"); err == nil {
		t.Fatal("accepted directory not present in registry")
	}
}

func TestRestartRequiresPersistedDirectory(t *testing.T) {
	root := t.TempDir()
	b, _ := testBridge(t, root)
	beginPage(t, b, "page-one")
	b.directories = newDirectoryRegistry("")
	mount, err := b.pick("project", b.nonce, "page-one")
	if err != nil || mount.Warning == "" {
		t.Fatalf("pick = %#v, %v", mount, err)
	}
	request, err := json.Marshal(RestartContext{Project: RestartSource{Kind: "desktop", Name: "game", Identity: mount.Identity}, Restarted: true})
	if err != nil {
		t.Fatal(err)
	}
	started, terminated := false, false
	b.restart = func(RestartContext) error { started = true; return nil }
	b.terminate = func() { terminated = true }
	if err := b.restartProcess(string(request), b.nonce, "page-one"); err == nil {
		t.Fatal("restart accepted session-only directory")
	}
	if started || terminated {
		t.Fatal("failed restart changed application lifecycle")
	}
	b.directories.path = filepath.Join(t.TempDir(), "directories.json")
	if err := b.restartProcess(string(request), b.nonce, "page-one"); err != nil {
		t.Fatal(err)
	}
	if _, ok := newDirectoryRegistry(b.directories.path).resolve(mount.Identity); !ok || !started || !terminated {
		t.Fatalf("restart identity persisted=%v started=%v terminated=%v", ok, started, terminated)
	}
}

func TestRestartContextAutomaticPackages(t *testing.T) {
	packages := []RestartPackage{{Path: "first", ID: "example", Priority: 5}}
	context := RestartContext{Project: RestartSource{Kind: "player"}, AutomaticPackages: &packages, Restarted: true}
	data, err := marshalRestartContext(context)
	if err != nil {
		t.Fatal(err)
	}
	result, err := decodeRestartContext(string(data))
	if err != nil {
		t.Fatal(err)
	}
	if result.AutomaticPackages == nil || len(*result.AutomaticPackages) != 1 || (*result.AutomaticPackages)[0] != packages[0] {
		t.Fatalf("automatic packages = %#v", result.AutomaticPackages)
	}
	empty := []RestartPackage{}
	context.AutomaticPackages = &empty
	data, err = marshalRestartContext(context)
	if err != nil {
		t.Fatal(err)
	}
	result, err = decodeRestartContext(string(data))
	if err != nil || result.AutomaticPackages == nil || len(*result.AutomaticPackages) != 0 {
		t.Fatalf("empty automatic packages = %#v, %v", result, err)
	}
}

func TestRestartContextLargePackageSelection(t *testing.T) {
	packages := make([]RestartPackage, 50)
	for i := range packages {
		packages[i] = RestartPackage{Path: fmt.Sprintf("package%d", i), ID: fmt.Sprintf("id%d", i), Priority: int32(i)}
	}
	context := RestartContext{Project: RestartSource{Kind: "player"}, AutomaticPackages: &packages}
	data, err := marshalRestartContext(context)
	if err != nil {
		t.Fatal(err)
	}
	result, err := decodeRestartContext(string(data))
	if err != nil || result.AutomaticPackages == nil || !slices.Equal(*result.AutomaticPackages, packages) {
		t.Fatalf("large package selection = %#v, %v", result, err)
	}
}
