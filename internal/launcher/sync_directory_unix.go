//go:build !windows

package launcher

import "os"

func syncDirectory(dir *os.File) error { return dir.Sync() }
