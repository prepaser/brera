//go:build !windows

package launcher

import "os"

func acquireSnapshotGuard(_ *os.File) func() { return nil }
