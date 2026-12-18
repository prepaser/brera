//go:build !windows

package main

import (
	"errors"
	"os"
	"syscall"
)

func lockFile(file *os.File, tryOnly bool) error {
	flags := syscall.LOCK_EX
	if tryOnly {
		flags |= syscall.LOCK_NB
	}
	return syscall.Flock(int(file.Fd()), flags)
}
func unlockFile(file *os.File) error { return syscall.Flock(int(file.Fd()), syscall.LOCK_UN) }
func isLockBusy(err error) bool {
	return errors.Is(err, syscall.EWOULDBLOCK) || errors.Is(err, syscall.EAGAIN)
}
