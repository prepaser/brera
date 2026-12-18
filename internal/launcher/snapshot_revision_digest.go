//go:build !linux

package launcher

import (
	"io/fs"
	"os"
)

func verifyCapturedDigest(file *os.File, before fs.FileInfo, expected string) error {
	actual, err := fileETag(file)
	if err != nil {
		return err
	}
	after, err := file.Stat()
	if err != nil {
		return err
	}
	if !os.SameFile(before, after) || before.Size() != after.Size() ||
		!before.ModTime().Equal(after.ModTime()) || actual != expected {
		return errSnapshotChanged
	}
	return nil
}
