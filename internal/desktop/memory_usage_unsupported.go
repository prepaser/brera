//go:build !linux && !windows

package desktop

func processMemoryUsage(func() bool) (int64, error) {
	return 0, errMemoryUsageUnsupported
}
