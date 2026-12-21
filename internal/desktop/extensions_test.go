package desktop

import (
	"bytes"
	"encoding/base64"
	"errors"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"testing"
)

func extensionIDs(entries []extensionEntry) []string {
	ids := make([]string, 0, len(entries))
	for _, entry := range entries {
		ids = append(ids, entry.ID)
	}
	slices.Sort(ids)
	return ids
}

func TestDesktopExtensionStore(t *testing.T) {
	store := &extensionStore{directory: filepath.Join(t.TempDir(), "extensions")}
	ids, err := store.list()
	if err != nil || ids == nil || len(ids) != 0 {
		t.Fatalf("initial extension list = %#v, %v", ids, err)
	}
	zip := []byte("PK\x03\x04test archive")
	encoded := base64.StdEncoding.EncodeToString(zip)
	for _, id := range []string{"first", "한국어", "é"} {
		if err := store.install(id, encoded); err != nil {
			t.Fatalf("install %q: %v", id, err)
		}
		value, err := store.read(id)
		if err != nil || value != encoded {
			t.Fatalf("read %q = %q, %v", id, value, err)
		}
	}
	ids, err = store.list()
	if err != nil || strings.Join(extensionIDs(ids), ",") != "first,é,한국어" {
		t.Fatalf("installed list = %#v, %v", ids, err)
	}
	if err := store.install("first", base64.StdEncoding.EncodeToString([]byte("replacement"))); err == nil {
		t.Fatal("replaced installed extension")
	}
	if value, err := store.read("first"); err != nil || value != encoded {
		t.Fatalf("duplicate install changed archive = %q, %v", value, err)
	}
	if err := store.install("broken", "not!base64"); err == nil {
		t.Fatal("accepted invalid base64")
	}
	if _, err := store.read("broken"); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("invalid archive was committed: %v", err)
	}
	for _, id := range []string{"", ".", "..", "../x", `x\y`, "\x00", " x", "x\n"} {
		if err := store.install(id, encoded); err == nil {
			t.Errorf("accepted id %q", id)
		}
	}
	if err := store.remove("first"); err != nil {
		t.Fatal(err)
	}
	if err := store.remove("first"); err != nil {
		t.Fatal(err)
	}
	if _, err := store.read("first"); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("removed archive remains readable: %v", err)
	}
	ids, err = store.list()
	if err != nil || strings.Join(extensionIDs(ids), ",") != "é,한국어" {
		t.Fatalf("list after removal = %#v, %v", ids, err)
	}
}

func TestDesktopExtensionStoreConcurrentInstall(t *testing.T) {
	directory := t.TempDir()
	first, second := &extensionStore{directory: directory}, &extensionStore{directory: directory}
	var wg sync.WaitGroup
	errorsFound := make([]error, 2)
	for i, store := range []*extensionStore{first, second} {
		wg.Go(func() {
			errorsFound[i] = store.install("same", base64.StdEncoding.EncodeToString([]byte{byte(i + 1)}))
		})
	}
	wg.Wait()
	if (errorsFound[0] == nil) == (errorsFound[1] == nil) {
		t.Fatalf("install results = %#v", errorsFound)
	}
	data, err := first.read("same")
	if err != nil || (data != "AQ==" && data != "Ag==") {
		t.Fatalf("installed data = %q, %v", data, err)
	}
}

func TestDesktopExtensionStoreIsolatesDamagedHeader(t *testing.T) {
	store := &extensionStore{directory: t.TempDir()}
	path, key, err := store.path("corrupted")
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte("invalid"), 0o600); err != nil {
		t.Fatal(err)
	}
	if _, err := store.read("corrupted"); err == nil {
		t.Fatal("accepted damaged header")
	}
	if err := store.install("valid", base64.StdEncoding.EncodeToString([]byte("zip"))); err != nil {
		t.Fatal(err)
	}
	catalog, err := store.list()
	if err != nil || len(catalog) != 2 || !slices.ContainsFunc(catalog, func(item extensionEntry) bool {
		return item.Key == key && item.Error != ""
	}) {
		t.Fatalf("mixed catalog = %#v, %v", catalog, err)
	}
	if err := store.removeDamaged(key); err != nil {
		t.Fatal(err)
	}
	remaining, err := store.list()
	if err != nil || len(remaining) != 1 || remaining[0].ID != "valid" {
		t.Fatalf("remaining catalog = %#v, %v", remaining, err)
	}
	if err := store.removeDamaged(remaining[0].Key); err == nil {
		t.Fatal("removed healthy extension as damaged")
	}
}

func TestDesktopExtensionBridgeAuthorization(t *testing.T) {
	store := &extensionStore{directory: t.TempDir()}
	b := &bridge{nonce: "session-secret", extensions: store}
	value := base64.StdEncoding.EncodeToString([]byte("zip"))
	if err := b.installExtension("example", value, "wrong"); err == nil {
		t.Fatal("unauthorized install")
	}
	if _, err := b.listExtensions("wrong"); err == nil {
		t.Fatal("unauthorized list")
	}
	if err := b.installExtension("example", value, b.nonce); err != nil {
		t.Fatal(err)
	}
	if _, err := b.readExtension("example", "wrong"); err == nil {
		t.Fatal("unauthorized read")
	}
	if err := b.removeExtension("example", "wrong"); err == nil {
		t.Fatal("unauthorized removal")
	}
	ids, err := b.listExtensions(b.nonce)
	if err != nil || strings.Join(extensionIDs(ids), ",") != "example" {
		t.Fatalf("bridge extension list = %#v, %v", ids, err)
	}
	data, err := b.readExtension("example", b.nonce)
	if err != nil || !bytes.Equal([]byte(data), []byte(value)) {
		t.Fatalf("bridge extension data = %q, %v", data, err)
	}
	if err := b.removeExtension("example", b.nonce); err != nil {
		t.Fatal(err)
	}
	b.mu.Lock()
	b.closed = true
	b.mu.Unlock()
	if _, err := b.listExtensions(b.nonce); err == nil {
		t.Fatal("closed bridge accepted list")
	}
}
