//go:build !linux && !darwin && !windows

package launcher

import (
	"io/fs"
	"os"
)

func verifyCapturedRevision(file *os.File, before fs.FileInfo, expected string, _ bool) error {
	return verifyCapturedDigest(file, before, expected)
}
