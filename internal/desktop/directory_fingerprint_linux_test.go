//go:build linux

package desktop

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"golang.org/x/sys/unix"
)

func TestDirectoryStatProofSurvivesDeviceRenumbering(t *testing.T) {
	fs := unix.Statfs_t{Type: unix.EXT4_SUPER_MAGIC, Fsid: unix.Fsid{Val: [2]int32{12, 34}}}
	stat := unix.Statx_t{Mask: unix.STATX_INO | unix.STATX_BTIME | unix.STATX_TYPE, Mode: unix.S_IFDIR, Ino: 99, Btime: unix.StatxTimestamp{Sec: 123, Nsec: 456}, Dev_major: 8, Dev_minor: 1}
	original := directoryStatProof(fs, stat)
	stat.Dev_major, stat.Dev_minor = 259, 3
	if original == "" || directoryStatProof(fs, stat) != original {
		t.Fatal("device renumbering changed a stable filesystem proof")
	}
	stat.Btime.Nsec++
	if directoryStatProof(fs, stat) == original {
		t.Fatal("different incarnation reused the same proof")
	}
	stat.Btime.Nsec--
	fs.Type = unix.TMPFS_MAGIC
	if directoryStatProof(fs, stat) != "" {
		t.Fatal("accepted an unsupported filesystem proof")
	}
	fs.Type = unix.BTRFS_SUPER_MAGIC
	if directoryStatProof(fs, stat) != "" {
		t.Fatal("accepted btrfs without subvolume identity")
	}
	stat.Mask |= unix.STATX_SUBVOL
	stat.Subvol = 7
	first := directoryStatProof(fs, stat)
	stat.Subvol = 8
	if first == "" || directoryStatProof(fs, stat) == first {
		t.Fatal("different subvolumes reused the same proof")
	}
}

func TestDirectoryAliasRegistrySurvivesDeviceRenumberedProof(t *testing.T) {
	root := t.TempDir()
	file, err := os.Open(root)
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	original := directoryFingerprint(file)
	if original == "" {
		t.Skip("filesystem has no stable directory proof")
	}
	registryPath := filepath.Join(t.TempDir(), "directories.json")
	first, _, _, err := newDirectoryRegistry(registryPath).verifiedAliases("native-path:"+strings.Repeat("a", 64), root, file)
	if err != nil || first == "" {
		t.Fatalf("first=%q err=%v", first, err)
	}
	var fs unix.Statfs_t
	var stat unix.Statx_t
	if err := unix.Fstatfs(int(file.Fd()), &fs); err != nil {
		t.Fatal(err)
	}
	if err := unix.Statx(int(file.Fd()), "", unix.AT_EMPTY_PATH, unix.STATX_INO|unix.STATX_BTIME|unix.STATX_TYPE|unix.STATX_SUBVOL, &stat); err != nil {
		t.Fatal(err)
	}
	stat.Dev_major++
	stat.Dev_minor++
	if proof := directoryStatProof(fs, stat); proof != original {
		t.Fatalf("renumbered proof=%q original=%q", proof, original)
	}
	second, aliases, _, err := newDirectoryRegistry(registryPath).verifiedAliases("native-path:"+strings.Repeat("b", 64), root, file)
	if err != nil || second != first || len(aliases) == 0 {
		t.Fatalf("second=%q aliases=%v err=%v", second, aliases, err)
	}
}
