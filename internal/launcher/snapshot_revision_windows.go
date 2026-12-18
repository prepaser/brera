package launcher

import (
	"io/fs"
	"os"
	"strings"

	"golang.org/x/sys/windows"
)

var reopenSnapshotFile = windows.NewLazySystemDLL("kernel32.dll").NewProc("ReOpenFile")

func acquireSnapshotGuard(file *os.File) func() {
	handle := windows.Handle(file.Fd())
	var filesystem [64]uint16
	if err := windows.GetVolumeInformationByHandle(handle, nil, 0, nil, nil, nil, &filesystem[0], uint32(len(filesystem))); err != nil ||
		!strings.EqualFold(windows.UTF16ToString(filesystem[:]), "NTFS") {
		return nil
	}
	var path [windows.MAX_LONG_PATH]uint16
	length, err := windows.GetFinalPathNameByHandle(handle, &path[0], uint32(len(path)), 0)
	if err != nil || length >= uint32(len(path)) {
		return nil
	}
	name := windows.UTF16ToString(path[:length])
	if len(name) < 7 || !strings.HasPrefix(name, `\\?\`) || name[5:7] != `:\` {
		return nil
	}
	root, err := windows.UTF16PtrFromString(name[4:7])
	if err != nil || windows.GetDriveType(root) != windows.DRIVE_FIXED {
		return nil
	}
	value, _, _ := reopenSnapshotFile.Call(uintptr(handle), windows.GENERIC_READ, windows.FILE_SHARE_READ|windows.FILE_SHARE_DELETE, 0)
	guard := windows.Handle(value)
	if guard == windows.InvalidHandle {
		return nil
	}
	return func() { _ = windows.CloseHandle(guard) }
}

func verifyCapturedRevision(file *os.File, before fs.FileInfo, expected string, guarded bool) error {
	if !guarded {
		return verifyCapturedDigest(file, before, expected)
	}
	after, err := file.Stat()
	if err != nil {
		return err
	}
	if !os.SameFile(before, after) || before.Size() != after.Size() || !before.ModTime().Equal(after.ModTime()) {
		return errSnapshotChanged
	}
	return nil
}
