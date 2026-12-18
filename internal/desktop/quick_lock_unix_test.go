//go:build !windows

package desktop

import (
	"context"
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"syscall"
	"testing"
	"time"
)

func TestQuickFileLockExcludesOtherHandles(t *testing.T) {
	directory := t.TempDir()
	const key = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
	release, err := acquireQuickFileLock(directory, key)
	if err != nil {
		t.Fatal(err)
	}
	held := true
	defer func() {
		if held {
			release()
		}
	}()
	file, err := os.OpenFile(filepath.Join(directory, key+".lock"), os.O_RDWR, 0o600)
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	try := func() error { return syscall.Flock(int(file.Fd()), syscall.LOCK_EX|syscall.LOCK_NB) }
	if err := try(); !errors.Is(err, syscall.EWOULDBLOCK) {
		if err == nil {
			_ = syscall.Flock(int(file.Fd()), syscall.LOCK_UN)
		}
		t.Fatalf("second handle acquired a held lock: %v", err)
	}
	release()
	held = false
	if err := try(); err != nil {
		t.Fatalf("second handle could not acquire a released lock: %v", err)
	}
	if err := syscall.Flock(int(file.Fd()), syscall.LOCK_UN); err != nil {
		t.Fatal(err)
	}
}

func TestSettingsReadHoldsEntryLockUntilReadCompletes(t *testing.T) {
	const rootEnv = "BRERA_TEST_SETTINGS_READ_LOCK_ROOT"
	if directory := os.Getenv(rootEnv); directory != "" {
		store := &settingsStore{path: filepath.Join(directory, "settings.json")}
		const key = "brera.settings"
		if err := syscall.Mkfifo(store.entryPath(key), 0o600); err != nil {
			t.Fatal(err)
		}
		type readResult struct {
			value string
			err   error
		}
		done := make(chan readResult, 1)
		go func() {
			value, err := store.read(key)
			done <- readResult{value, err}
		}()
		deadline := time.Now().Add(5 * time.Second)
		var writer *os.File
		for writer == nil {
			fd, err := syscall.Open(store.entryPath(key), syscall.O_WRONLY|syscall.O_NONBLOCK, 0)
			if err == nil {
				writer = os.NewFile(uintptr(fd), store.entryPath(key))
				break
			}
			if !errors.Is(err, syscall.ENXIO) || time.Now().After(deadline) {
				t.Fatalf("settings read did not open the FIFO: %v", err)
			}
			select {
			case result := <-done:
				t.Fatalf("settings read ended before reaching the FIFO: %v", result.err)
			case <-time.After(10 * time.Millisecond):
			}
		}
		defer writer.Close()
		contender, err := os.OpenFile(filepath.Join(directory, store.entryKey(key)+".lock"), os.O_RDWR, 0o600)
		if err != nil {
			t.Fatal(err)
		}
		defer contender.Close()
		try := func() error { return syscall.Flock(int(contender.Fd()), syscall.LOCK_EX|syscall.LOCK_NB) }
		if err := try(); !errors.Is(err, syscall.EWOULDBLOCK) {
			if err == nil {
				_ = syscall.Flock(int(contender.Fd()), syscall.LOCK_UN)
			}
			t.Fatalf("settings read released its lock before completing I/O: %v", err)
		}
		const expected = `{"value":"saved"}`
		if _, err := writer.WriteString(expected); err != nil {
			t.Fatal(err)
		}
		if err := writer.Close(); err != nil {
			t.Fatal(err)
		}
		select {
		case result := <-done:
			if result.err != nil || result.value != expected {
				t.Fatalf("settings read = %q, %v", result.value, result.err)
			}
		case <-time.After(5 * time.Second):
			t.Fatal("settings read did not finish")
		}
		if err := try(); err != nil {
			t.Fatalf("settings read retained its lock: %v", err)
		}
		if err := syscall.Flock(int(contender.Fd()), syscall.LOCK_UN); err != nil {
			t.Fatal(err)
		}
		return
	}
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, os.Args[0], "-test.run=^TestSettingsReadHoldsEntryLockUntilReadCompletes$", "-test.timeout=12s")
	cmd.Env = append(os.Environ(), rootEnv+"="+t.TempDir())
	output, err := cmd.CombinedOutput()
	if ctx.Err() != nil {
		t.Fatalf("settings lock check did not terminate: %v\n%s", ctx.Err(), output)
	}
	if err != nil {
		t.Fatalf("settings lock check failed: %v\n%s", err, output)
	}
}
