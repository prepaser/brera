//go:build windows

package launcher

import (
	"errors"
	"os"
	"syscall"
)

func syncDirectory(dir *os.File) error {
	err := dir.Sync()
	if isUnsupportedDirectorySync(err) {
		return nil
	}
	return err
}

// Go opens os.Root directories without GENERIC_WRITE. FlushFileBuffers may
// therefore reject an otherwise valid directory handle on Windows.
func isUnsupportedDirectorySync(err error) bool {
	for _, code := range []syscall.Errno{1, 5, 6, 50} {
		if errors.Is(err, code) {
			return true
		}
	}
	return false
}
