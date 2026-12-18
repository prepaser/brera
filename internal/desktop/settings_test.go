package desktop

import (
	"bufio"
	"context"
	"encoding/base64"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"
)

func TestSettingsStoreRuntimeTimestampAcrossProcesses(t *testing.T) {
	if path := os.Getenv("BRERA_TEST_SETTINGS_PATH"); path != "" {
		store := &settingsStore{path: path}
		if os.Getenv("BRERA_TEST_SETTINGS_WAIT") == "1" {
			fmt.Println("READY")
			var token [1]byte
			if _, err := os.Stdin.Read(token[:]); err != nil {
				t.Fatal(err)
			}
		}
		if err := store.writeWithSequence("runtime", os.Getenv("BRERA_TEST_SETTINGS_VALUE"), store.beginWriter(), 1); err != nil {
			t.Fatal(err)
		}
		return
	}
	path := filepath.Join(t.TempDir(), "settings.json")
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	child := func(value string) *exec.Cmd {
		cmd := exec.CommandContext(ctx, os.Args[0], "-test.run=^TestSettingsStoreRuntimeTimestampAcrossProcesses$")
		cmd.Env = append(os.Environ(), "BRERA_TEST_SETTINGS_PATH="+path, "BRERA_TEST_SETTINGS_VALUE="+value)
		return cmd
	}
	old := child(`{"savedAt":100,"mode":"old"}`)
	old.Env = append(old.Env, "BRERA_TEST_SETTINGS_WAIT=1")
	input, err := old.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	output, err := old.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := old.Start(); err != nil {
		t.Fatal(err)
	}
	defer func() { _ = old.Process.Kill(); _ = old.Wait() }()
	if line, err := bufio.NewReader(output).ReadString('\n'); err != nil || line != "READY\n" {
		t.Fatalf("older writer did not start: %q, %v", line, err)
	}
	if output, err := child(`{"savedAt":200,"mode":"new"}`).CombinedOutput(); err != nil {
		t.Fatalf("newer writer failed: %s, %v", output, err)
	}
	if _, err := input.Write([]byte("x")); err != nil {
		t.Fatal(err)
	}
	input.Close()
	if err := old.Wait(); err != nil {
		t.Fatal(err)
	}
	store := &settingsStore{path: path}
	value, err := store.read("runtime")
	if err != nil || !strings.Contains(value, `"mode":"new"`) {
		t.Fatalf("delayed writer replaced newer settings: %q, %v", value, err)
	}
}

func TestSettingsStoreRuntimeTimestampPolicy(t *testing.T) {
	store := &settingsStore{path: filepath.Join(t.TempDir(), "settings.json")}
	for _, test := range []struct {
		value string
		want  string
	}{
		{`{"savedAt":5,"value":"first"}`, `{"savedAt":5,"value":"first"}`},
		{`{"savedAt":4,"value":"older"}`, `{"savedAt":5,"value":"first"}`},
		{`{"savedAt":1.5,"value":"invalid"}`, `{"savedAt":5,"value":"first"}`},
		{`{"savedAt":9007199254740992,"value":"unsafe"}`, `{"savedAt":5,"value":"first"}`},
		{`{"value":"missing"}`, `{"savedAt":5,"value":"first"}`},
		{`{"savedAt":5,"value":"equal"}`, `{"savedAt":5,"value":"equal"}`},
	} {
		if err := store.write("runtime", test.value); err != nil {
			t.Fatal(err)
		}
		got, err := store.read("runtime")
		if err != nil || got != test.want {
			t.Fatalf("write %s: got %q, %v; want %s", test.value, got, err, test.want)
		}
	}
	if err := store.write("other", `{"savedAt":200}`); err != nil {
		t.Fatal(err)
	}
	if err := store.write("other", `{"savedAt":100}`); err != nil {
		t.Fatal(err)
	}
	if got, err := store.read("other"); err != nil || got != `{"savedAt":100}` {
		t.Fatalf("timestamp affected another key: %q, %v", got, err)
	}
}

func TestSettingsStoreRoundTripAndAtomicReplacement(t *testing.T) {
	store := &settingsStore{path: filepath.Join(t.TempDir(), "brera", "settings.json")}
	if value, err := store.read("brera.settings"); err != nil || value != "" {
		t.Fatalf("read missing settings = %q, %v", value, err)
	}
	if err := store.write("brera.settings", `{"quickSaveMode":"project"}`); err != nil {
		t.Fatal(err)
	}
	if err := store.write("brera.font", `{"family":"Noto Sans"}`); err != nil {
		t.Fatal(err)
	}
	value, err := store.read("brera.settings")
	if err != nil || value != `{"quickSaveMode":"project"}` {
		t.Fatalf("read settings = %q, %v", value, err)
	}
	if _, err := os.Stat(store.entryPath("brera.settings")); err != nil {
		t.Fatal(err)
	}
	if err := store.write("brera.settings", `not-json`); err == nil {
		t.Fatal("accepted invalid settings JSON")
	}
}

func TestQuickSaveRecoversOwnedPayloadStage(t *testing.T) {
	dir := t.TempDir()
	store := &quickStore{directory: dir}
	key := strings.Repeat("a", 64)
	otherKey := strings.Repeat("b", 64)
	stage := filepath.Join(dir, ".brera-quick-"+key+".tmp")
	otherStage := filepath.Join(dir, ".brera-quick-"+otherKey+".tmp")
	legacyStage := filepath.Join(dir, ".brera-old.tmp")
	for _, name := range []string{stage, otherStage, legacyStage} {
		if err := os.WriteFile(name, []byte("interrupted"), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	unlock, err := acquireQuickFileLock(dir, key)
	if err != nil {
		t.Fatal(err)
	}
	done := make(chan error, 1)
	go func() { done <- store.write(key, base64.StdEncoding.EncodeToString([]byte("saved")), true) }()
	select {
	case err := <-done:
		unlock()
		t.Fatalf("save bypassed active key lock: %v", err)
	case <-time.After(50 * time.Millisecond):
	}
	if data, err := os.ReadFile(stage); err != nil || string(data) != "interrupted" {
		unlock()
		t.Fatalf("active stage changed: %q, %v", data, err)
	}
	unlock()
	if err := <-done; err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(stage); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("owned stage remains: %v", err)
	}
	for _, name := range []string{otherStage, legacyStage} {
		if data, err := os.ReadFile(name); err != nil || string(data) != "interrupted" {
			t.Fatalf("unrelated stage changed: %q, %v", data, err)
		}
	}
	if got, err := store.read(key); err != nil || got != base64.StdEncoding.EncodeToString([]byte("saved")) {
		t.Fatalf("saved payload = %q, %v", got, err)
	}
}

func TestSettingsStoreCompareAndWrite(t *testing.T) {
	store := &settingsStore{path: filepath.Join(t.TempDir(), "brera", "settings.json")}
	key := "brera.settings"
	first := `{"quickSaveMode":"project"}`
	second := `{"quickSaveMode":"global"}`
	if err := store.write(key, first); err != nil {
		t.Fatal(err)
	}
	if matched, err := store.compareAndWrite(key, `{"quickSaveMode":"stale"}`, second); err != nil || matched {
		t.Fatalf("stale compare = %v, %v", matched, err)
	}
	if value, err := store.read(key); err != nil || value != first {
		t.Fatalf("value after stale compare = %q, %v", value, err)
	}
	if matched, err := store.compareAndWrite(key, first, second); err != nil || !matched {
		t.Fatalf("matching compare = %v, %v", matched, err)
	}
	if value, err := store.read(key); err != nil || value != second {
		t.Fatalf("value after matching compare = %q, %v", value, err)
	}
}

func TestSettingsStoreRejectsLateSequencedWrites(t *testing.T) {
	store := &settingsStore{path: filepath.Join(t.TempDir(), "brera", "settings.json")}
	key := "brera.settings"
	for round := uint64(0); round < 64; round++ {
		oldRevision := round*2 + 1
		newRevision := oldRevision + 1
		start := make(chan struct{})
		var group sync.WaitGroup
		group.Add(2)
		go func() {
			defer group.Done()
			<-start
			_ = store.writeWithSequence(key, `{"value":"old"}`, 1, oldRevision)
		}()
		go func() {
			defer group.Done()
			<-start
			_ = store.writeWithSequence(key, `{"value":"new"}`, 1, newRevision)
		}()
		close(start)
		group.Wait()
		value, err := store.read(key)
		if err != nil {
			t.Fatal(err)
		}
		if value != `{"value":"new"}` {
			t.Fatalf("late write replaced newest value: got %s at revision %d", value, newRevision)
		}
	}
}

func TestSettingsStoreRejectsLateEpoch(t *testing.T) {
	store := &settingsStore{path: filepath.Join(t.TempDir(), "brera", "settings.json")}
	key := "brera.settings"
	oldEpoch := store.beginWriter()
	newEpoch := store.beginWriter()
	if err := store.writeWithSequence(key, `{"value":"old"}`, oldEpoch, 1); err != nil {
		t.Fatal(err)
	}
	if err := store.writeWithSequence(key, `{"value":"new"}`, newEpoch, 1); err != nil {
		t.Fatal(err)
	}
	if err := store.writeWithSequence(key, `{"value":"late-old"}`, oldEpoch, 2); err != nil {
		t.Fatal(err)
	}
	value, err := store.read(key)
	if err != nil {
		t.Fatal(err)
	}
	if value != `{"value":"new"}` {
		t.Fatalf("retired writer replaced current value: got %s", value)
	}
}

func TestSettingsStoreEpochsArePerKey(t *testing.T) {
	store := &settingsStore{path: filepath.Join(t.TempDir(), "brera", "settings.json")}
	oldEpoch := store.beginWriter()
	newEpoch := store.beginWriter()
	if err := store.writeWithSequence("first", `{"value":"old"}`, oldEpoch, 1); err != nil {
		t.Fatal(err)
	}
	if err := store.writeWithSequence("first", `{"value":"new"}`, newEpoch, 1); err != nil {
		t.Fatal(err)
	}
	if err := store.writeWithSequence("second", `{"value":"old"}`, oldEpoch, 2); err != nil {
		t.Fatal(err)
	}
	if value, err := store.read("second"); err != nil || value != `{"value":"old"}` {
		t.Fatalf("independent old epoch write = %q, %v", value, err)
	}
}

func TestSettingsStoresSharePerEntryLock(t *testing.T) {
	directory := filepath.Join(t.TempDir(), "brera")
	first := &settingsStore{path: filepath.Join(directory, "settings.json")}
	second := &settingsStore{path: filepath.Join(directory, "settings.json")}
	key := "brera.settings"
	lockPath := filepath.Join(directory, first.entryKey(key)+".lock")
	if err := os.MkdirAll(lockPath, 0o700); err != nil {
		t.Fatal(err)
	}
	for _, store := range []*settingsStore{first, second} {
		err := store.write(key, `{"quickSaveMode":"project"}`)
		var pathErr *os.PathError
		if !errors.As(err, &pathErr) || pathErr.Path != lockPath {
			t.Fatalf("settings write bypassed per-entry lock: %v", err)
		}
	}
	if _, err := os.Stat(first.entryPath(key)); !os.IsNotExist(err) {
		t.Fatalf("settings write changed the destination: %v", err)
	}
	if err := os.Remove(lockPath); err != nil {
		t.Fatal(err)
	}
	if err := second.write(key, `{"quickSaveMode":"project"}`); err != nil {
		t.Fatal(err)
	}
	if value, err := first.read(key); err != nil || value != `{"quickSaveMode":"project"}` {
		t.Fatalf("settings write after lock recovery: %q, %v", value, err)
	}
}

func TestSettingsStoreReadSharesPerEntryLock(t *testing.T) {
	directory := filepath.Join(t.TempDir(), "brera")
	first := &settingsStore{path: filepath.Join(directory, "settings.json")}
	second := &settingsStore{path: filepath.Join(directory, "settings.json")}
	key := "brera.settings"
	lockPath := filepath.Join(directory, first.entryKey(key)+".lock")
	if err := os.MkdirAll(lockPath, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(first.entryPath(key), []byte(`{"quickSaveMode":"project"}`), 0o600); err != nil {
		t.Fatal(err)
	}
	for _, store := range []*settingsStore{first, second} {
		value, err := store.read(key)
		var pathErr *os.PathError
		if !errors.As(err, &pathErr) || pathErr.Path != lockPath || value != "" {
			t.Fatalf("settings read bypassed per-entry lock: %q, %v", value, err)
		}
	}
	if err := os.Remove(lockPath); err != nil {
		t.Fatal(err)
	}
	for _, store := range []*settingsStore{first, second} {
		if value, err := store.read(key); err != nil || value != `{"quickSaveMode":"project"}` {
			t.Fatalf("settings read after lock recovery: %q, %v", value, err)
		}
	}
}

func TestQuickStoreRoundTripAndAuthority(t *testing.T) {
	store := &quickStore{directory: filepath.Join(t.TempDir(), "quick")}
	key := "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
	encoded := base64.StdEncoding.EncodeToString([]byte("snapshot"))
	if err := store.write(key, encoded, true); err != nil {
		t.Fatal(err)
	}
	got, err := store.read(key)
	if err != nil || got != encoded {
		t.Fatalf("quick save = %q, %v", got, err)
	}
	authoritative, err := store.authoritative(key)
	if err != nil || !authoritative {
		t.Fatalf("authority = %v, %v", authoritative, err)
	}
	if err := store.write(key, encoded, false); err != nil {
		t.Fatal(err)
	}
	authoritative, err = store.authoritative(key)
	if err != nil || authoritative {
		t.Fatalf("authority after non-authoritative write = %v, %v", authoritative, err)
	}
}

func TestQuickStoreReadSharesPerEntryLock(t *testing.T) {
	directory := filepath.Join(t.TempDir(), "quick")
	store := &quickStore{directory: directory}
	key := "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
	payload := []byte("saved")
	if err := store.write(key, base64.StdEncoding.EncodeToString(payload), true); err != nil {
		t.Fatal(err)
	}
	lockPath := filepath.Join(directory, key+".lock")
	if err := os.Remove(lockPath); err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(lockPath, 0o700); err != nil {
		t.Fatal(err)
	}
	value, err := store.read(key)
	var pathErr *os.PathError
	if !errors.As(err, &pathErr) || pathErr.Path != lockPath || value != "" {
		t.Fatalf("quick-save read bypassed per-entry lock: %q, %v", value, err)
	}
	if err := os.Remove(lockPath); err != nil {
		t.Fatal(err)
	}
	if value, err := store.read(key); err != nil || value != base64.StdEncoding.EncodeToString(payload) {
		t.Fatalf("quick-save read after lock recovery: %q, %v", value, err)
	}
}

func TestQuickStoreJournalAndAuthorityAreAtomic(t *testing.T) {
	store := &quickStore{directory: filepath.Join(t.TempDir(), "quick")}
	key := "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
	if err := store.write(key, base64.StdEncoding.EncodeToString([]byte("old")), true); err != nil {
		t.Fatal(err)
	}
	if err := store.writeJournal(key, `{"version":1}`); err != nil {
		t.Fatal(err)
	}
	journal, err := store.readJournal(key)
	if err != nil || journal != `{"version":1}` {
		t.Fatalf("journal = %q, %v", journal, err)
	}
	if err := store.clearAuthority(key); err != nil {
		t.Fatal(err)
	}
	authoritative, err := store.authoritative(key)
	if err != nil || authoritative {
		t.Fatalf("authority after clear = %v, %v", authoritative, err)
	}
	journal, err = store.readJournal(key)
	if err != nil || journal != "" {
		t.Fatalf("journal after clear = %q, %v", journal, err)
	}
	if err := store.writeJournal(key, ""); err != nil {
		t.Fatal(err)
	}
	journal, err = store.readJournal(key)
	if err != nil || journal != "" {
		t.Fatalf("cleared journal = %q, %v", journal, err)
	}
}

func TestQuickStoreCASDoesNotOverwriteNewerRecord(t *testing.T) {
	directory := filepath.Join(t.TempDir(), "quick")
	first := &quickStore{directory: directory}
	second := &quickStore{directory: directory}
	key := "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
	if err := first.write(key, base64.StdEncoding.EncodeToString([]byte("old")), true); err != nil {
		t.Fatal(err)
	}
	tokenA := `{"version":1,"token":"a"}`
	if err := first.writeJournal(key, tokenA); err != nil {
		t.Fatal(err)
	}
	if err := second.write(key, base64.StdEncoding.EncodeToString([]byte("new")), true); err != nil {
		t.Fatal(err)
	}
	if finalized, err := first.finalizeIfJournal(key, tokenA); err != nil || finalized {
		t.Fatalf("stale finalize = %v, %v", finalized, err)
	}
	encoded, err := second.read(key)
	if err != nil || encoded != base64.StdEncoding.EncodeToString([]byte("new")) {
		t.Fatalf("new payload after stale finalize = %q, %v", encoded, err)
	}
	authoritative, err := second.authoritative(key)
	if err != nil || !authoritative {
		t.Fatalf("new authority = %v, %v", authoritative, err)
	}
	tokenB := `{"version":1,"token":"b"}`
	if err := second.writeJournal(key, tokenB); err != nil {
		t.Fatal(err)
	}
	if discarded, err := first.discardIfJournal(key, tokenA); err != nil || discarded {
		t.Fatalf("stale discard = %v, %v", discarded, err)
	}
	journal, err := second.readJournal(key)
	if err != nil || journal != tokenB {
		t.Fatalf("new journal after stale discard = %q, %v", journal, err)
	}
}

func TestSettingsStoreRejectsInvalidKeys(t *testing.T) {
	store := &settingsStore{path: filepath.Join(t.TempDir(), "settings.json")}
	for _, key := range []string{"", string(make([]byte, maxSettingsKey+1))} {
		if err := store.write(key, `null`); err == nil {
			t.Fatalf("accepted invalid key %q", key)
		}
	}
}

func TestQuickStoreRejectsHeaderOnlyRecord(t *testing.T) {
	store := &quickStore{directory: t.TempDir()}
	key := "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
	if err := store.write(key, "", true); err == nil {
		t.Fatal("accepted empty snapshot")
	}
	if err := os.WriteFile(filepath.Join(store.directory, key+".brq"), []byte{1}, 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := store.read(key); err == nil {
		t.Fatal("accepted truncated snapshot")
	}
	if _, err := store.authoritative(key); err == nil {
		t.Fatal("accepted truncated authority record")
	}
}

func TestBridgeStorageRequiresNonce(t *testing.T) {
	b, _ := testBridge(t, "/games/example")
	b.settings = &settingsStore{path: filepath.Join(t.TempDir(), "settings.json")}
	b.quick = &quickStore{directory: filepath.Join(t.TempDir(), "quick")}
	if _, err := b.readSettings("runtime", "wrong"); err == nil {
		t.Fatal("settings read accepted an invalid nonce")
	}
	firstEpoch, err := b.beginSettingsWriter(b.nonce)
	if err != nil {
		t.Fatal(err)
	}
	secondEpoch, err := b.beginSettingsWriter(b.nonce)
	if err != nil || secondEpoch <= firstEpoch {
		t.Fatalf("settings writer epochs = %d, %d, %v", firstEpoch, secondEpoch, err)
	}
	if err := b.writeSettings("runtime", `{"ok":true}`, 0, 0, b.nonce); err != nil {
		t.Fatal(err)
	}
	value, err := b.readSettings("runtime", b.nonce)
	if err != nil || value != `{"ok":true}` {
		t.Fatalf("settings bridge read = %q, %v", value, err)
	}
	if matched, err := b.compareSettings("runtime", `{"ok":false}`, `{"ok":false}`, 0, 0, b.nonce); err != nil || matched {
		t.Fatalf("stale settings compare = %v, %v", matched, err)
	}
	if matched, err := b.compareSettings("runtime", `{"ok":true}`, `{"ok":false}`, 0, 0, b.nonce); err != nil || !matched {
		t.Fatalf("settings compare = %v, %v", matched, err)
	}
	if value, err := b.readSettings("runtime", b.nonce); err != nil || value != `{"ok":false}` {
		t.Fatalf("settings bridge compare result = %q, %v", value, err)
	}
	if _, err := b.compareSettings("runtime", `{"ok":false}`, `{}`, 0, 0, "wrong"); err == nil {
		t.Fatal("settings compare accepted an invalid nonce")
	}
	if err := b.writeQuickSave("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef", "AQI=", true, "", "", "wrong"); err == nil {
		t.Fatal("quick-save write accepted an invalid nonce")
	}
}

func TestBridgeQuitRequiresNonce(t *testing.T) {
	for _, player := range []bool{false, true} {
		t.Run(fmt.Sprintf("player=%t", player), func(t *testing.T) {
			b, _ := testBridge(t, "/games/example")
			b.playerMode = player
			beginPage(t, b, "1:page")
			called := false
			b.terminate = func() { called = true }
			if err := b.quit("wrong", "1:page"); err == nil {
				t.Fatal("quit accepted an invalid nonce")
			}
			if err := b.quit(b.nonce, "1:stale"); err == nil {
				t.Fatal("quit accepted a stale page")
			}
			if called {
				t.Fatal("quit terminated after an invalid request")
			}
			if err := b.quit(b.nonce, "1:page"); err != nil {
				t.Fatal(err)
			}
			if !called {
				t.Fatal("quit did not request termination")
			}
		})
	}
}

func TestBridgeQuitClosesBeforeTerminate(t *testing.T) {
	b, _ := testBridge(t, "/games/example")
	beginPage(t, b, "page")
	called := false
	b.terminate = func() {
		called = true
		b.close()
	}
	if err := b.quit(b.nonce, "page"); err != nil {
		t.Fatal(err)
	}
	if !called {
		t.Fatal("quit did not request termination")
	}
	if err := b.writeSettings("runtime", `{}`, 0, 0, b.nonce); err == nil {
		t.Fatal("closed bridge accepted a storage callback")
	}
}
