//go:build windows

package main

import (
	"fmt"
	"syscall"
)

const processQueryLimitedInformation = 0x1000

func runtimeProcessAlive(pid int) bool {
	if pid <= 0 {
		return false
	}
	handle, err := syscall.OpenProcess(processQueryLimitedInformation, false, uint32(pid))
	if err != nil {
		return false
	}
	return syscall.CloseHandle(handle) == nil
}

func runtimeProcessStartTime(pid int) string {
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

func runtimeProcessScope() string { return "" }
