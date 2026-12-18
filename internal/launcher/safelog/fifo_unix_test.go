//go:build unix

package safelog

import (
	"path/filepath"
	"syscall"
	"testing"
	"time"
)

func TestOpenRejectsFIFOWithoutBlocking(t *testing.T) {
	root := t.TempDir()
	if err := syscall.Mkfifo(filepath.Join(root, testLogName), 0o600); err != nil {
		t.Fatal(err)
	}
	done := make(chan error, 1)
	go func() {
		file, err := Open(root, testLogName)
		if file != nil {
			file.Close()
		}
		done <- err
	}()
	select {
	case err := <-done:
		if err == nil {
			t.Fatal("FIFO log was opened")
		}
	case <-time.After(time.Second):
		t.Fatal("opening FIFO log blocked")
	}
}
