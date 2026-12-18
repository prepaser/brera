//go:build linux || darwin

package launcher

import (
	"os"
	"path"
)

func renameNoReplace(root *os.Root, source, destination string) error {
	from, err := root.Open(path.Dir(source))
	if err != nil {
		return err
	}
	defer from.Close()
	to, err := root.Open(path.Dir(destination))
	if err != nil {
		return err
	}
	defer to.Close()
	return renameNoReplaceAt(int(from.Fd()), path.Base(source), int(to.Fd()), path.Base(destination))
}
