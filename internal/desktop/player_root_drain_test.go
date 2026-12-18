package desktop

import (
	"context"
	"io"
	"net/http"
	"os"
	"strings"
	"testing"
	"time"

	"brera/internal/launcher"
)

func TestPlayerQuickLockWaitsForPriorRootMutation(t *testing.T) {
	root := t.TempDir()
	server, err := launcher.Start(context.Background(), launcher.Config{Root: root, HTML: []byte("<html></html>"), WindowOwned: true})
	if err != nil {
		t.Fatal(err)
	}
	defer server.Close()
	player := quickTestBridge(t.TempDir(), "", "nonce")
	player.playerMode = true
	player.now = time.Now
	player.rootMutations = server.MutationBarrier
	if err := player.begin("1:first", "nonce"); err != nil {
		t.Fatal(err)
	}
	waitForQuickLock(t, player, "1:first", "nonce")

	start := func(name string) (*io.PipeWriter, <-chan error) {
		t.Helper()
		reader, writer := io.Pipe()
		request, err := http.NewRequest(http.MethodPut, strings.TrimSuffix(server.URL(), "player.html")+name, reader)
		if err != nil {
			t.Fatal(err)
		}
		done := make(chan error, 1)
		go func() {
			response, err := http.DefaultClient.Do(request)
			if err == nil {
				response.Body.Close()
				if response.StatusCode != http.StatusCreated {
					err = io.ErrUnexpectedEOF
				}
			}
			done <- err
		}()
		if _, err := writer.Write([]byte("start")); err != nil {
			t.Fatal(err)
		}
		return writer, done
	}
	waitUploads := func(want int) {
		t.Helper()
		deadline := time.Now().Add(5 * time.Second)
		for time.Now().Before(deadline) {
			entries, err := os.ReadDir(root)
			if err != nil {
				t.Fatal(err)
			}
			count := 0
			for _, entry := range entries {
				if strings.HasPrefix(entry.Name(), ".brera-put-") {
					count++
				}
			}
			if count >= want {
				return
			}
			time.Sleep(5 * time.Millisecond)
		}
		t.Fatal("uploads did not start")
	}
	old, oldDone := start("old")
	defer old.Close()
	waitUploads(1)
	if err := player.begin("2:second", "nonce"); err != nil {
		t.Fatal(err)
	}
	assertQuickLockBusy(t, player, "2:second", "nonce")
	later, laterDone := start("later")
	defer later.Close()
	waitUploads(2)
	if err := old.Close(); err != nil {
		t.Fatal(err)
	}
	if err := <-oldDone; err != nil {
		t.Fatal(err)
	}
	newToken := waitForQuickLock(t, player, "2:second", "nonce")
	if err := player.unlockQuickSave(newToken, "2:second", "nonce"); err != nil {
		t.Fatal(err)
	}
	if err := later.Close(); err != nil {
		t.Fatal(err)
	}
	if err := <-laterDone; err != nil {
		t.Fatal(err)
	}
}
