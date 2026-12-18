package launcher

import (
	"errors"
	"os"
	"path/filepath"
	"testing"

	"golang.org/x/sys/windows"
)

func TestWindowsSnapshotGuardExcludesWritersAndWritableMappings(t *testing.T) {
	name := filepath.Join(t.TempDir(), "snapshot.dat")
	if err := os.WriteFile(name, []byte("snapshot"), 0o600); err != nil {
		t.Fatal(err)
	}
	file, err := os.Open(name)
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	guard := acquireSnapshotGuard(file)
	if guard == nil {
		t.Skip("local NTFS snapshot guard unavailable")
	}
	if writer, err := os.OpenFile(name, os.O_RDWR, 0); err == nil {
		writer.Close()
		guard()
		t.Fatal("snapshot guard admitted a new writer")
	}
	guard()
	writer, err := os.OpenFile(name, os.O_RDWR, 0)
	if err != nil {
		t.Fatalf("writer after releasing guard: %v", err)
	}
	if second := acquireSnapshotGuard(file); second != nil {
		second()
		writer.Close()
		t.Fatal("snapshot guard admitted an existing writer")
	}
	mapping, err := windows.CreateFileMapping(windows.Handle(writer.Fd()), nil, windows.PAGE_READWRITE, 0, 0, nil)
	if err != nil {
		writer.Close()
		t.Fatal(err)
	}
	defer windows.CloseHandle(mapping)
	view, err := windows.MapViewOfFile(mapping, windows.FILE_MAP_WRITE, 0, 0, 0)
	if err != nil {
		writer.Close()
		t.Fatal(err)
	}
	defer windows.UnmapViewOfFile(view)
	if err := writer.Close(); err != nil {
		t.Fatal(err)
	}
	if second := acquireSnapshotGuard(file); second != nil {
		second()
		t.Fatal("snapshot guard admitted an existing writable mapping")
	}
}

func TestWindowsSnapshotDigestFallback(t *testing.T) {
	name := filepath.Join(t.TempDir(), "snapshot.dat")
	if err := os.WriteFile(name, []byte("before"), 0o600); err != nil {
		t.Fatal(err)
	}
	file, err := os.Open(name)
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	before, err := file.Stat()
	if err != nil {
		t.Fatal(err)
	}
	if err := verifyCapturedRevision(file, before, "incorrect digest", false); !errors.Is(err, errSnapshotChanged) {
		t.Fatalf("unguarded digest verification: %v", err)
	}
}
