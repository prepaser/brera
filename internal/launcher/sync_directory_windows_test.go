//go:build windows

package launcher

import (
	"fmt"
	"syscall"
	"testing"
)

func TestUnsupportedDirectorySync(t *testing.T) {
	for _, code := range []syscall.Errno{1, 5, 6, 50} {
		if !isUnsupportedDirectorySync(code) || !isUnsupportedDirectorySync(fmt.Errorf("wrap: %w", code)) {
			t.Fatalf("errno %d was not allowed", code)
		}
	}
	if isUnsupportedDirectorySync(syscall.Errno(32)) {
		t.Fatal("unexpected errno was allowed")
	}
}
