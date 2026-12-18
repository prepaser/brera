// Package safelog opens root-confined regular log files without following links.
package safelog

import (
	"errors"
	"os"
)

var errUnsafe = errors.New("unsafe log file")

// Open opens name for append or creates it with owner-only permissions.
func Open(rootPath, name string) (*os.File, error) {
	root, err := os.OpenRoot(rootPath)
	if err != nil {
		return nil, err
	}
	defer root.Close()

	before, err := root.Lstat(name)
	if errors.Is(err, os.ErrNotExist) {
		return root.OpenFile(name, os.O_WRONLY|os.O_APPEND|os.O_CREATE|os.O_EXCL, 0o600)
	}
	if err != nil || !before.Mode().IsRegular() {
		return nil, errors.Join(err, errUnsafe)
	}
	file, err := openExisting(root, name)
	if err != nil {
		return nil, err
	}
	after, pathErr := root.Lstat(name)
	opened, fileErr := file.Stat()
	if pathErr != nil || fileErr != nil || !after.Mode().IsRegular() || !opened.Mode().IsRegular() || !os.SameFile(after, opened) {
		file.Close()
		return nil, errors.Join(pathErr, fileErr, errUnsafe)
	}
	return file, nil
}
