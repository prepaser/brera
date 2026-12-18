package launcher

import (
	"errors"
	"os"
	"path/filepath"
	"testing"
	"time"

	"golang.org/x/sys/unix"
)

func TestAPFSSnapshotRevisionUsesChangeTime(t *testing.T) {
	name := filepath.Join(t.TempDir(), "snapshot.dat")
	if err := os.WriteFile(name, []byte("before"), 0o600); err != nil {
		t.Fatal(err)
	}
	file, err := os.Open(name)
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	var filesystem unix.Statfs_t
	if unix.Fstatfs(int(file.Fd()), &filesystem) != nil || filesystem.Flags&unix.MNT_LOCAL == 0 || unix.ByteSliceToString(filesystem.Fstypename[:]) != "apfs" {
		t.Skip("local APFS is unavailable")
	}
	before, err := file.Stat()
	if err != nil {
		t.Fatal(err)
	}
	if err := verifyCapturedRevision(file, before, "invalid digest", false); err != nil {
		t.Fatalf("unchanged APFS file required digest verification: %v", err)
	}
	if err := os.WriteFile(name, []byte("after!"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Chtimes(name, time.Now(), before.ModTime()); err != nil {
		t.Fatal(err)
	}
	if err := verifyCapturedRevision(file, before, "invalid digest", false); !errors.Is(err, errSnapshotChanged) {
		t.Fatalf("changed file with restored mtime: %v", err)
	}
}
