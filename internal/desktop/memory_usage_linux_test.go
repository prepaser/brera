//go:build linux

package desktop

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"testing"
)

func TestParseLinuxProcessStatHandlesParenthesesAndUsesStartTime(t *testing.T) {
	fields := make([]string, 22)
	for index := range fields {
		fields[index] = "0"
	}
	fields[0] = "S"
	fields[1] = "7"
	fields[19] = "12345"
	fields[21] = "42"
	process, err := parseLinuxProcessStat(8, "8 (name ) with ) chars) "+strings.Join(fields, " "), 4096)
	if err != nil {
		t.Fatal(err)
	}
	if process.parentPID != 7 || process.startTime != 12345 || process.residentBytes != 42*4096 {
		t.Fatalf("parsed process = %#v", process)
	}
}

func TestLinuxProcessSnapshotDoesNotHideAccessFailures(t *testing.T) {
	root := t.TempDir()
	if err := os.Mkdir(filepath.Join(root, "8"), 0o700); err != nil {
		t.Fatal(err)
	}
	_, err := readLinuxProcessSnapshot(root, func() bool { return true }, func(int) (bool, error) { return true, nil }, 4096)
	if !errors.Is(err, syscall.ENOENT) {
		t.Fatalf("missing live process stat error = %v, want ENOENT", err)
	}
	processes, err := readLinuxProcessSnapshot(root, func() bool { return true }, func(int) (bool, error) { return false, nil }, 4096)
	if err != nil || len(processes) != 0 {
		t.Fatalf("verified exited process snapshot = %#v, %v", processes, err)
	}
}
