//go:build unix

package launcher

import (
	"errors"
	"io/fs"
	"os"
	"syscall"
)

func regularFileLinkCount(_ *os.File, info fs.FileInfo) (uint64, error) {
	stat, ok := info.Sys().(*syscall.Stat_t)
	if !ok {
		return 0, errors.New("read file link count")
	}
	return uint64(stat.Nlink), nil
}

func privateInfoMayHaveAlias(info fs.FileInfo) bool {
	stat, ok := info.Sys().(*syscall.Stat_t)
	return !ok || stat.Nlink > 1
}
