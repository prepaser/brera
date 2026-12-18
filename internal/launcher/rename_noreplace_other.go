//go:build !linux && !darwin && !windows

package launcher

import (
	"errors"
	"os"
)

func renameNoReplace(root *os.Root, source, destination string) error {
	return errors.New("atomic no-replace rename is unavailable")
}
