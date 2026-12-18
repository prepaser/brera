package desktop

import (
	"encoding/base64"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"
)

func TestStoreKeysProgressIndependently(t *testing.T) {
	for _, kind := range []string{"settings", "quick"} {
		t.Run(kind, func(t *testing.T) {
			dir := t.TempDir()
			store := &settingsStore{path: filepath.Join(dir, "settings.json")}
			quick := &quickStore{directory: dir}
			held := store.entryKey("held")
			if kind == "quick" {
				held = strings.Repeat("a", 64)
			}
			unlock, err := acquireQuickFileLock(dir, held)
			if err != nil {
				t.Fatal(err)
			}
			release := sync.OnceFunc(unlock)
			defer release()
			first := make(chan error, 1)
			epoch := store.beginWriter()
			encoded := base64.StdEncoding.EncodeToString([]byte("saved"))
			go func() {
				if kind == "quick" {
					first <- quick.write(held, encoded, false)
				} else {
					first <- store.writeWithSequence("held", `{"v":1}`, epoch, 1)
				}
			}()
			select {
			case err := <-first:
				t.Fatalf("held writer completed: %v", err)
			case <-time.After(25 * time.Millisecond):
			}
			other := make(chan error, 1)
			go func() {
				if kind == "quick" {
					other <- quick.write(strings.Repeat("b", 64), encoded, false)
					return
				}
				next := store.beginWriter()
				if err := store.writeWithSequence("other", `{"v":2}`, next, 1); err != nil {
					other <- err
					return
				}
				_, err := store.compareAndWriteWithSequence("other", `{"v":2}`, `{"v":3}`, next, 2)
				other <- err
			}()
			select {
			case err := <-other:
				if err != nil {
					t.Fatal(err)
				}
			case <-time.After(5 * time.Second):
				t.Fatal("unrelated key blocked behind file lock")
			}
			release()
			select {
			case err := <-first:
				if err != nil {
					t.Fatal(err)
				}
			case <-time.After(5 * time.Second):
				t.Fatal("held writer did not finish")
			}
		})
	}
}
