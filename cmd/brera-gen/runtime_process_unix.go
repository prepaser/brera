//go:build !windows

package main

import (
	"errors"
	"os"
	"os/exec"
	"runtime"
	"strconv"
	"strings"
	"syscall"
)

func runtimeProcessAlive(pid int) bool {
	if pid <= 0 {
		return false
	}
	process, err := os.FindProcess(pid)
	if err != nil {
		return false
	}
	err = process.Signal(syscall.Signal(0))
	return err == nil || errors.Is(err, syscall.EPERM)
}

func runtimeProcessStartTime(pid int) string {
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

func runtimeProcessScope() string {
	if runtime.GOOS != "linux" {
		return ""
	}
	bootID, bootErr := os.ReadFile("/proc/sys/kernel/random/boot_id")
	namespace, namespaceErr := os.Readlink("/proc/self/ns/pid")
	if bootErr != nil || namespaceErr != nil {
		return ""
	}
	boot := strings.TrimSpace(string(bootID))
	namespace = strings.TrimSpace(namespace)
	if boot == "" || namespace == "" {
		return ""
	}
	return boot + "/" + namespace
}
