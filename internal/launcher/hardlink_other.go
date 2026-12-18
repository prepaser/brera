//go:build !unix && !windows

package launcher

import (
	"errors"
	"io/fs"
	"os"
)

func regularFileLinkCount(_ *os.File, _ fs.FileInfo) (uint64, error) {
	return 0, errors.New("read file link count")
}

func privateInfoMayHaveAlias(_ fs.FileInfo) bool { return true }
