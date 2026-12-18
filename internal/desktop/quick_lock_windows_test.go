package desktop

import (
	"errors"
	"os"
	"path/filepath"
	"testing"

	"golang.org/x/sys/windows"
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
	var overlapped windows.Overlapped
	handle := windows.Handle(file.Fd())
	try := func() error {
		return windows.LockFileEx(handle, windows.LOCKFILE_EXCLUSIVE_LOCK|windows.LOCKFILE_FAIL_IMMEDIATELY, 0, 0xffffffff, 0, &overlapped)
	}
	unlock := func() error { return windows.UnlockFileEx(handle, 0, 0xffffffff, 0, &overlapped) }
	if err := try(); !errors.Is(err, windows.ERROR_LOCK_VIOLATION) {
		if err == nil {
			_ = unlock()
		}
		t.Fatalf("second handle acquired a held lock: %v", err)
	}
	release()
	held = false
	overlapped = windows.Overlapped{}
	if err := try(); err != nil {
		t.Fatalf("second handle could not acquire a released lock: %v", err)
	}
	if err := unlock(); err != nil {
		t.Fatal(err)
	}
}
