//go:build windows

package launcher

import (
	"errors"
	"os"
	"path"
	"unsafe"

	"golang.org/x/sys/windows"
)

type renameInformation struct {
	replaceIfExists byte
	rootDirectory   windows.Handle
	fileNameLength  uint32
	fileName        [1]uint16
}

func renameNoReplace(root *os.Root, source, destination string) error {
	from, err := root.Open(path.Dir(source))
	if err != nil {
		return err
	}
	defer from.Close()
	to, err := root.Open(path.Dir(destination))
	if err != nil {
		return err
	}
	defer to.Close()
	name, err := windows.NewNTUnicodeString(path.Base(source))
	if err != nil {
		return err
	}
	attrs := windows.OBJECT_ATTRIBUTES{
		Length:        uint32(unsafe.Sizeof(windows.OBJECT_ATTRIBUTES{})),
		RootDirectory: windows.Handle(from.Fd()),
		ObjectName:    name,
		Attributes:    windows.OBJ_CASE_INSENSITIVE,
	}
	var handle windows.Handle
	var ioStatus windows.IO_STATUS_BLOCK
	err = windows.NtCreateFile(&handle, windows.SYNCHRONIZE|windows.DELETE, &attrs, &ioStatus, nil, 0,
		windows.FILE_SHARE_DELETE|windows.FILE_SHARE_READ|windows.FILE_SHARE_WRITE, windows.FILE_OPEN,
		windows.FILE_OPEN_REPARSE_POINT|windows.FILE_OPEN_FOR_BACKUP_INTENT|windows.FILE_SYNCHRONOUS_IO_NONALERT, 0, 0)
	if err != nil {
		return renameNTError(err)
	}
	defer windows.CloseHandle(handle)
	target, err := windows.UTF16FromString(path.Base(destination))
	if err != nil {
		return err
	}
	target = target[:len(target)-1]
	var layout renameInformation
	offset := unsafe.Offsetof(layout.fileName)
	size := int(offset) + len(target)*2
	buffer := make([]byte, size)
	info := (*renameInformation)(unsafe.Pointer(&buffer[0]))
	info.rootDirectory = windows.Handle(to.Fd())
	info.fileNameLength = uint32(len(target) * 2)
	copy(unsafe.Slice(&info.fileName[0], len(target)), target)
	return renameNTError(windows.NtSetInformationFile(handle, &ioStatus, &buffer[0], uint32(len(buffer)), windows.FileRenameInformation))
}

func renameNTError(err error) error {
	var status windows.NTStatus
	if errors.As(err, &status) {
		return status.Errno()
	}
	return err
}
