package desktop

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestRestartPreservesRequiredDirectoriesAtRegistryLimit(t *testing.T) {
	root := t.TempDir()
	project := filepath.Join(root, "project")
	extension := filepath.Join(root, "extension")
	for _, p := range []string{project, extension} {
		if err := os.Mkdir(p, 0700); err != nil {
			t.Fatal(err)
		}
	}
	storePath := filepath.Join(root, "directories.json")
	projectEntry := directoryRegistryEntry{Path: project, Identity: stableDirectoryIdentity(project)}
	entries := make([]directoryRegistryEntry, 0, 64)
	for n := range 33 {
		p := fmt.Sprintf("/fake/%02d-%s", n, strings.Repeat("x", 3700))
		entries = append(entries, directoryRegistryEntry{Path: p, Identity: canonicalDirectoryIdentity(p)})
	}
	var raw []byte
	for size := 1; size < 6000; size++ {
		p := "/last/" + strings.Repeat("x", size)
		candidate := directoryRegistryEntry{Path: p, Identity: canonicalDirectoryIdentity(p)}
		items := append(append(append([]directoryRegistryEntry{}, entries...), candidate), projectEntry)
		data, _ := json.Marshal(directoryRegistryData{Version: 1, Entries: items})
		if len(data) > maxDirectoryRegistryBytes-40 {
			break
		}
		raw = data
	}
	if len(raw) < maxDirectoryRegistryBytes-150 {
		t.Fatalf("fixture length=%d", len(raw))
	}
	if err := os.WriteFile(storePath, raw, 0600); err != nil {
		t.Fatal(err)
	}
	b, _ := testBridge(t, project)
	beginPage(t, b, "page-one")
	r := newDirectoryRegistry("")
	extIdentity := stableDirectoryIdentity(extension)
	if err := r.remember(extIdentity, extension); err == nil {
		t.Fatal("expected missing registry path")
	}
	r.path = storePath
	b.directories = r
	request, _ := json.Marshal(RestartContext{Project: RestartSource{Kind: "desktop", Name: "project", Identity: projectEntry.Identity}, Extension: &RestartSource{Kind: "desktop", Name: "extension", Identity: extIdentity}, Restarted: true})
	var childProject, childExtension, terminated bool
	b.restart = func(context RestartContext) error {
		child := newDirectoryRegistry(storePath)
		_, childProject = child.resolve(context.Project.Identity)
		_, childExtension = child.resolve(context.Extension.Identity)
		return nil
	}
	b.terminate = func() { terminated = true }
	err := b.restartProcess(string(request), b.nonce, "page-one")
	t.Logf("initialBytes=%d error=%v terminated=%v childProject=%v childExtension=%v", len(raw), err, terminated, childProject, childExtension)
	if err != nil || !terminated || !childProject || !childExtension {
		t.Fatalf("unexpected result")
	}
}

func TestRestartPreservesRequiredDirectories(t *testing.T) {
	root := t.TempDir()
	project := filepath.Join(root, "project")
	extension := filepath.Join(root, "extension")
	for _, p := range []string{project, extension} {
		if err := os.Mkdir(p, 0700); err != nil {
			t.Fatal(err)
		}
	}
	storePath := filepath.Join(root, "directories.json")
	durable := newDirectoryRegistry(storePath)
	id := stableDirectoryIdentity(project)
	if err := durable.remember(id, project); err != nil {
		t.Fatal(err)
	}
	r := newDirectoryRegistry("")
	extID := stableDirectoryIdentity(extension)
	if err := r.remember(extID, extension); err == nil {
		t.Fatal("expected pending extension")
	}
	r.path = storePath
	b, _ := testBridge(t, project)
	beginPage(t, b, "page-one")
	b.directories = r
	request, _ := json.Marshal(RestartContext{Project: RestartSource{Kind: "desktop", Name: "project", Identity: id}, Extension: &RestartSource{Kind: "desktop", Name: "extension", Identity: extID}, Restarted: true})
	var a, c, terminated bool
	b.restart = func(context RestartContext) error {
		child := newDirectoryRegistry(storePath)
		_, a = child.resolve(context.Project.Identity)
		_, c = child.resolve(context.Extension.Identity)
		return nil
	}
	b.terminate = func() { terminated = true }
	err := b.restartProcess(string(request), b.nonce, "page-one")
	t.Logf("smallRegistry error=%v terminated=%v childProject=%v childExtension=%v", err, terminated, a, c)
	if err != nil || !terminated || !a || !c {
		t.Fatalf("unexpected control")
	}
}

func TestRestartDoesNotRewriteDurableDirectories(t *testing.T) {
	root := t.TempDir()
	path := filepath.Join(root, "directories.json")
	registry := newDirectoryRegistry(path)
	identity := stableDirectoryIdentity(root)
	if err := registry.remember(identity, root); err != nil {
		t.Fatal(err)
	}
	before, err := os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := registry.prepareForRestart([]string{identity}, nil); err != nil {
		t.Fatal(err)
	}
	after, err := os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}
	if !os.SameFile(before, after) {
		t.Fatal("rewrote a durable directory registry")
	}
}

func TestRestartHandoffSurvivesConcurrentHistoryEviction(t *testing.T) {
	root := t.TempDir()
	project := filepath.Join(root, "project")
	extension := filepath.Join(root, "extension")
	for _, path := range []string{project, extension} {
		if err := os.Mkdir(path, 0o700); err != nil {
			t.Fatal(err)
		}
	}
	projectID := stableDirectoryIdentity(project)
	extensionID := stableDirectoryIdentity(extension)
	entries := make([]directoryRegistryEntry, 0, maxDirectoryRegistryEntries)
	for index := range maxDirectoryRegistryEntries - 2 {
		path := filepath.Join(root, fmt.Sprintf("history-%02d", index))
		entries = append(entries, directoryRegistryEntry{Identity: stableDirectoryIdentity(path), Path: path})
	}
	entries = append(entries, directoryRegistryEntry{Identity: projectID, Path: project}, directoryRegistryEntry{Identity: extensionID, Path: extension})
	path := filepath.Join(root, "directories.json")
	data, err := json.Marshal(directoryRegistryData{Version: 1, Entries: entries})
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, data, 0o600); err != nil {
		t.Fatal(err)
	}
	b, _ := testBridge(t, project)
	beginPage(t, b, "page-one")
	b.directories = newDirectoryRegistry(path)
	request, err := json.Marshal(RestartContext{
		Project:   RestartSource{Kind: "desktop", Name: "project", Identity: projectID},
		Extension: &RestartSource{Kind: "desktop", Name: "extension", Identity: extensionID},
		Restarted: true,
	})
	if err != nil {
		t.Fatal(err)
	}
	started := make(chan RestartContext, 1)
	terminated := make(chan struct{}, 1)
	b.restart = func(context RestartContext) error { started <- context; return nil }
	b.terminate = func() { terminated <- struct{}{} }
	b.operationWG.Add(1)
	done := make(chan error, 1)
	go func() { done <- b.restartProcess(string(request), b.nonce, "page-one") }()
	deadline := time.Now().Add(5 * time.Second)
	for {
		b.mu.Lock()
		restarting := b.restarting
		b.mu.Unlock()
		if restarting {
			break
		}
		if time.Now().After(deadline) {
			b.operationWG.Done()
			t.Fatal("restart did not start")
		}
		time.Sleep(time.Millisecond)
	}
	other := newDirectoryRegistry(path)
	for index := range 2 {
		newPath := filepath.Join(root, fmt.Sprintf("new-%d", index))
		if err := os.Mkdir(newPath, 0o700); err != nil {
			b.operationWG.Done()
			t.Fatal(err)
		}
		if err := other.remember(stableDirectoryIdentity(newPath), newPath); err != nil {
			b.operationWG.Done()
			t.Fatal(err)
		}
	}
	b.operationWG.Done()
	if err := <-done; err != nil {
		t.Fatal(err)
	}
	<-terminated
	handoff := <-started
	if _, ok := newDirectoryRegistry(path).resolve(projectID); ok {
		t.Fatal("fixture did not evict the project")
	}
	encoded, err := marshalRestartContext(handoff)
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(encoded), root) {
		t.Fatal("public restart context exposed directory paths")
	}
	environment := restartEnvironment([]string{restartProjectPathEnv + "=stale"}, encoded, handoff)
	values := make(map[string]string)
	for _, entry := range environment {
		key, value, _ := strings.Cut(entry, "=")
		values[key] = value
	}
	if values[restartProjectPathEnv] != project || values[restartExtensionPathEnv] != extension {
		t.Fatalf("restart directory environment = %#v", values)
	}
	for _, name := range []string{restartContextEnv, restartProjectPathEnv, restartExtensionPathEnv} {
		t.Setenv(name, values[name])
	}
	consumed, err := ConsumeRestartContext()
	if err != nil {
		t.Fatal(err)
	}
	if _, ok := os.LookupEnv(restartProjectPathEnv); ok {
		t.Fatal("project path remained in the environment")
	}
	if _, ok := os.LookupEnv(restartExtensionPathEnv); ok {
		t.Fatal("extension path remained in the environment")
	}
	if len(consumed.directories) != 2 || len(handoff.directories) != 2 {
		t.Fatalf("missing restart directories: %#v, %#v", handoff.directories, consumed.directories)
	}
	if script, err := restartContextInit(consumed); err != nil || strings.Contains(script, root) {
		t.Fatalf("public restart initialization exposed a directory path: %v", err)
	}
	child, _ := testBridge(t, project)
	beginPage(t, child, "page-two")
	child.directories = newDirectoryRegistry(path)
	child.restartPaths = make(map[string]string)
	for _, entry := range consumed.directories {
		child.restartPaths[entry.Identity] = entry.Path
	}
	for _, test := range []struct{ kind, identity string }{{"project", projectID}, {"extension", extensionID}} {
		mount, err := child.reopen(test.kind, child.nonce, "page-two", test.identity)
		if err != nil || mount.Identity != test.identity {
			t.Fatalf("restart reopen %s: %#v, %v", test.kind, mount, err)
		}
		if err := child.release(mount.MountID, child.nonce); err != nil {
			t.Fatal(err)
		}
	}
	required, err := child.directories.prepareForRestart([]string{projectID, extensionID}, child.restartPaths)
	if err != nil || len(required) != 2 {
		t.Fatalf("second restart did not retain the original directories: %#v, %v", required, err)
	}
}
