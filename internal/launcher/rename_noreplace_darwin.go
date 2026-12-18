//go:build darwin

package launcher

import "golang.org/x/sys/unix"

func renameNoReplaceAt(from int, source string, to int, destination string) error {
	return unix.RenameatxNp(from, source, to, destination, unix.RENAME_EXCL)
}
