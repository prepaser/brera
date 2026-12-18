package launcher

import (
	"io/fs"
	"os"
	"syscall"

	"golang.org/x/sys/unix"
)

func verifyCapturedRevision(file *os.File, before fs.FileInfo, expected string, _ bool) error {
	var filesystem unix.Statfs_t
	left, ok := before.Sys().(*syscall.Stat_t)
	if !ok || unix.Fstatfs(int(file.Fd()), &filesystem) != nil ||
		filesystem.Flags&unix.MNT_LOCAL == 0 || unix.ByteSliceToString(filesystem.Fstypename[:]) != "apfs" {
		return verifyCapturedDigest(file, before, expected)
	}
	after, err := file.Stat()
	if err != nil {
		return err
	}
	right, ok := after.Sys().(*syscall.Stat_t)
	if !ok || !os.SameFile(before, after) || before.Size() != after.Size() ||
		!before.ModTime().Equal(after.ModTime()) || left.Ctimespec != right.Ctimespec {
		return errSnapshotChanged
	}
	return nil
}
