package launcher

import (
	"io/fs"
	"os"
	"syscall"
)

func verifyCapturedRevision(file *os.File, before fs.FileInfo, _ string, _ bool) error {
	after, err := file.Stat()
	if err != nil {
		return err
	}
	left, leftOK := before.Sys().(*syscall.Stat_t)
	right, rightOK := after.Sys().(*syscall.Stat_t)
	if !leftOK || !rightOK || !os.SameFile(before, after) ||
		before.Size() != after.Size() || !before.ModTime().Equal(after.ModTime()) || left.Ctim != right.Ctim {
		return errSnapshotChanged
	}
	return nil
}
