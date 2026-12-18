//go:build !linux

package desktop

import "os"

func sameDirectoryFilesystem(_, _ *os.File) bool { return false }

func directoryFingerprint(_ *os.File) string { return "" }

func sameSelectedDirectory(left, right *os.File) bool {
	first, firstErr := left.Stat()
	second, secondErr := right.Stat()
	return firstErr == nil && secondErr == nil && os.SameFile(first, second)
}
