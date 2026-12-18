//go:build linux

package desktop

import (
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"os"

	"golang.org/x/sys/unix"
)

func directoryFingerprint(file *os.File) string {
	var fs unix.Statfs_t
	if err := unix.Fstatfs(int(file.Fd()), &fs); err != nil {
		return ""
	}
	var stat unix.Statx_t
	const required = unix.STATX_INO | unix.STATX_BTIME | unix.STATX_TYPE
	err := unix.Statx(int(file.Fd()), "", unix.AT_EMPTY_PATH, required|unix.STATX_SUBVOL, &stat)
	if errors.Is(err, unix.EINVAL) {
		err = unix.Statx(int(file.Fd()), "", unix.AT_EMPTY_PATH, required, &stat)
	}
	if err != nil {
		return ""
	}
	return directoryStatProof(fs, stat)
}

func directoryStatProof(fs unix.Statfs_t, stat unix.Statx_t) string {
	switch fs.Type {
	case unix.EXT4_SUPER_MAGIC, unix.XFS_SUPER_MAGIC, unix.BTRFS_SUPER_MAGIC:
	default:
		return ""
	}
	const required = unix.STATX_INO | unix.STATX_BTIME | unix.STATX_TYPE
	if stat.Mask&required != required || stat.Mode&unix.S_IFMT != unix.S_IFDIR || fs.Fsid.Val == [2]int32{} {
		return ""
	}
	if fs.Type == unix.BTRFS_SUPER_MAGIC && stat.Mask&unix.STATX_SUBVOL == 0 {
		return ""
	}
	value := fmt.Sprintf("brera-native-directory-proof\x00%d:%d:%d:%d:%d:%d:%d", fs.Type, fs.Fsid.Val[0], fs.Fsid.Val[1], stat.Subvol, stat.Ino, stat.Btime.Sec, stat.Btime.Nsec)
	digest := sha256.Sum256([]byte(value))
	return hex.EncodeToString(digest[:])
}

func sameSelectedDirectory(left, right *os.File) bool {
	first, firstErr := left.Stat()
	second, secondErr := right.Stat()
	if firstErr != nil || secondErr != nil || !os.SameFile(first, second) {
		return false
	}
	firstFingerprint, secondFingerprint := directoryFingerprint(left), directoryFingerprint(right)
	if firstFingerprint != "" || secondFingerprint != "" {
		return firstFingerprint != "" && firstFingerprint == secondFingerprint
	}
	var fs unix.Statfs_t
	return unix.Fstatfs(int(left.Fd()), &fs) == nil && fs.Type != unix.BTRFS_SUPER_MAGIC
}

func sameDirectoryFilesystem(left, right *os.File) bool {
	var first, second unix.Stat_t
	return unix.Fstat(int(left.Fd()), &first) == nil &&
		unix.Fstat(int(right.Fd()), &second) == nil && first.Dev == second.Dev
}
