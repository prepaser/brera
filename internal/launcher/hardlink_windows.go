//go:build windows

package launcher

import (
	"io/fs"
	"os"
	"syscall"
)

func regularFileLinkCount(file *os.File, _ fs.FileInfo) (uint64, error) {
	var info syscall.ByHandleFileInformation
	if err := syscall.GetFileInformationByHandle(syscall.Handle(file.Fd()), &info); err != nil {
		return 0, err
	}
	return uint64(info.NumberOfLinks), nil
}

func privateInfoMayHaveAlias(_ fs.FileInfo) bool { return true }
