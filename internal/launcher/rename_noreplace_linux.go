//go:build linux

package launcher

import "golang.org/x/sys/unix"

func renameNoReplaceAt(from int, source string, to int, destination string) error {
	return unix.Renameat2(from, source, to, destination, unix.RENAME_NOREPLACE)
}
