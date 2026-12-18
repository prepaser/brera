//go:build windows

package main

import (
	"fmt"
	"syscall"
)

const processQueryLimitedInformation = 0x1000
const errorInvalidParameter syscall.Errno = 87

func ownerAlive(pid int) (bool, bool) {
	if pid <= 0 {
		return false, true
	}
	process, err := syscall.OpenProcess(processQueryLimitedInformation, false, uint32(pid))
	if err != nil {
		if err == errorInvalidParameter {
			return false, true
		}
		return false, false
	}
	_ = syscall.CloseHandle(process)
	return true, true
}

func processStartTime(pid int) string {
	if pid <= 0 {
		return ""
	}
	handle, err := syscall.OpenProcess(processQueryLimitedInformation, false, uint32(pid))
	if err != nil {
		return ""
	}
	defer syscall.CloseHandle(handle)
	var creation, exit, kernel, user syscall.Filetime
	if err := syscall.GetProcessTimes(handle, &creation, &exit, &kernel, &user); err != nil {
		return ""
	}
	return fmt.Sprintf("%08x%08x", creation.HighDateTime, creation.LowDateTime)
}
func processScope() string { return "" }
