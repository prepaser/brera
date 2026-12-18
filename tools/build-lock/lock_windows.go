//go:build windows

package main

import (
	"errors"
	"os"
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

func lockFile(file *os.File, tryOnly bool) error {
	var overlapped lockOverlapped
	flags := uint32(lockFileExclusive)
	if tryOnly {
		flags |= 0x00000001
	}
	result, _, err := lockFileEx.Call(uintptr(file.Fd()), uintptr(flags), 0, 0xffffffff, 0, uintptr(unsafe.Pointer(&overlapped)))
	if result == 0 {
		return err
	}
	return nil
}

func isLockBusy(err error) bool {
	return errors.Is(err, syscall.Errno(33)) || errors.Is(err, syscall.Errno(158))
}

func unlockFile(file *os.File) error {
	var overlapped lockOverlapped
	result, _, err := unlockFileEx.Call(uintptr(file.Fd()), 0, 0xffffffff, 0, uintptr(unsafe.Pointer(&overlapped)))
	if result == 0 {
		return err
	}
	return nil
}
