//go:build !windows

package main

import (
	"os"
	"os/exec"
	"runtime"
	"strconv"
	"strings"
	"syscall"
)

func ownerAlive(pid int) (bool, bool) {
	if pid <= 0 {
		return false, true
	}
	err := syscall.Kill(pid, 0)
	if err == nil {
		return true, true
	}
	if err == syscall.ESRCH {
		return false, true
	}
	return false, false
}

func processStartTime(pid int) string {
	if pid <= 0 {
		return ""
	}
	if runtime.GOOS == "darwin" {
		output, err := exec.Command("ps", "-o", "lstart=", "-p", strconv.Itoa(pid)).Output()
		if err != nil {
			return ""
		}
		return strings.TrimSpace(string(output))
	}
	if runtime.GOOS != "linux" {
		return ""
	}
	data, err := os.ReadFile("/proc/" + strconv.Itoa(pid) + "/stat")
	if err != nil {
		return ""
	}
	line := string(data)
	index := strings.LastIndexByte(line, ')')
	if index < 0 {
		return ""
	}
	fields := strings.Fields(line[index+2:])
	if len(fields) <= 19 {
		return ""
	}
	return fields[19]
}

func processScope() string {
	if runtime.GOOS != "linux" {
		return ""
	}
	boot, bootErr := os.ReadFile("/proc/sys/kernel/random/boot_id")
	namespace, namespaceErr := os.Readlink("/proc/self/ns/pid")
	if bootErr != nil || namespaceErr != nil {
		return ""
	}
	return strings.TrimSpace(string(boot)) + "/" + strings.TrimSpace(namespace)
}
