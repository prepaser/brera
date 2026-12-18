//go:build !windows

package desktop

import "os"

func openTrackedDirectory(path string) (*os.File, error) { return os.Open(path) }
