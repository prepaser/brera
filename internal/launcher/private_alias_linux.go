package launcher

import (
	"bytes"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"syscall"

	"golang.org/x/sys/unix"
)

const cachePrivateAliases = true
const maxPrivateAliasWatches = 8192

type privateAliasWitness struct {
	fd     int
	mounts []byte
	dirty  bool
	count  int
}

func newPrivateAliasWitness() *privateAliasWitness {
	fd, err := unix.InotifyInit1(unix.IN_NONBLOCK | unix.IN_CLOEXEC)
	if err != nil {
		return nil
	}
	mounts, err := os.ReadFile("/proc/self/mountinfo")
	if err != nil {
		_ = unix.Close(fd)
		return nil
	}
	return &privateAliasWitness{fd: fd, mounts: mounts}
}

func (w *privateAliasWitness) add(dir *os.File) bool {
	if w.count >= maxPrivateAliasWatches {
		return false
	}
	const mask = unix.IN_CREATE | unix.IN_DELETE | unix.IN_MOVED_FROM | unix.IN_MOVED_TO |
		unix.IN_DELETE_SELF | unix.IN_MOVE_SELF | unix.IN_UNMOUNT | unix.IN_ATTRIB | unix.IN_ONLYDIR
	_, err := unix.InotifyAddWatch(w.fd, fmt.Sprintf("/proc/self/fd/%d", dir.Fd()), mask)
	if err == nil {
		w.count++
	}
	return err == nil
}

func (w *privateAliasWitness) valid() bool {
	if w.dirty {
		return false
	}
	mounts, err := os.ReadFile("/proc/self/mountinfo")
	if err != nil || !bytes.Equal(mounts, w.mounts) {
		w.dirty = true
		return false
	}
	var buf [4096]byte
	for {
		n, err := unix.Read(w.fd, buf[:])
		if n > 0 {
			w.dirty = true
			return false
		}
		if errors.Is(err, unix.EINTR) {
			continue
		}
		if errors.Is(err, unix.EAGAIN) {
			return true
		}
		w.dirty = true
		return false
	}
}

func (w *privateAliasWitness) close() {
	_ = unix.Close(w.fd)
}

func canCachePrivateAliasDirectory(dir *os.File) bool {
	var info syscall.Statfs_t
	if syscall.Fstatfs(int(dir.Fd()), &info) != nil {
		return false
	}
	switch uint64(info.Type) {
	case 0xef53, 0x58465342, 0x9123683e, 0x01021994:
		return true
	default:
		return false
	}
}

func samePrivateAliasDirectory(left, right fs.FileInfo) bool {
	a, aOK := left.Sys().(*syscall.Stat_t)
	b, bOK := right.Sys().(*syscall.Stat_t)
	return aOK && bOK && os.SameFile(left, right) && left.ModTime().Equal(right.ModTime()) && a.Ctim == b.Ctim
}
