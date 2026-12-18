//go:build windows

package desktop

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"syscall"
	"unsafe"
)

const lockFileExclusive = 0x00000002

var (
	kernel32     = syscall.NewLazyDLL("kernel32.dll")
	lockFileEx   = kernel32.NewProc("LockFileEx")
	unlockFileEx = kernel32.NewProc("UnlockFileEx")
)

type lockOverlapped struct {
	internal     uintptr
	internalHigh uintptr
	offLow       uint32
	offHigh      uint32
	hEvent       uintptr
}

func acquireQuickFileLock(directory, key string) (func(), error) {
	if err := os.MkdirAll(directory, 0o700); err != nil {
		return nil, fmt.Errorf("create quick-save directory: %w", err)
	}
	file, err := os.OpenFile(filepath.Join(directory, key+".lock"), os.O_CREATE|os.O_RDWR, 0o600)
	if err != nil {
		return nil, fmt.Errorf("open quick-save lock: %w", err)
	}
	var overlapped lockOverlapped
	result, _, callErr := lockFileEx.Call(uintptr(file.Fd()), lockFileExclusive, 0, 0xffffffff, 0, uintptr(unsafe.Pointer(&overlapped)))
	if result == 0 {
		_ = file.Close()
		return nil, fmt.Errorf("acquire quick-save lock: %w", callErr)
	}
	return func() {
		_, _, _ = unlockFileEx.Call(uintptr(file.Fd()), 0, 0xffffffff, 0, uintptr(unsafe.Pointer(&overlapped)))
		_ = file.Close()
	}, nil
}

func tryAcquireQuickFileLock(directory, key string) (func(), bool, error) {
	if err := os.MkdirAll(directory, 0o700); err != nil {
		return nil, false, fmt.Errorf("create quick-save directory: %w", err)
	}
	file, err := os.OpenFile(filepath.Join(directory, key+".lock"), os.O_CREATE|os.O_RDWR, 0o600)
	if err != nil {
		return nil, false, fmt.Errorf("open quick-save lock: %w", err)
	}
	var overlapped lockOverlapped
	const lockFileFailImmediately = 0x00000001
	result, _, callErr := lockFileEx.Call(uintptr(file.Fd()), lockFileExclusive|lockFileFailImmediately, 0, 0xffffffff, 0, uintptr(unsafe.Pointer(&overlapped)))
	if result == 0 {
		_ = file.Close()
		if errors.Is(callErr, syscall.Errno(33)) {
			return nil, false, nil
		}
		return nil, false, fmt.Errorf("acquire quick-save lock: %w", callErr)
	}
	return func() {
		_, _, _ = unlockFileEx.Call(uintptr(file.Fd()), 0, 0xffffffff, 0, uintptr(unsafe.Pointer(&overlapped)))
		_ = file.Close()
	}, true, nil
}
