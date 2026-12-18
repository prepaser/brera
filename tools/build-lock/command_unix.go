//go:build !windows

package main

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"
)

var supervisedCommandState struct {
	sync.Mutex
	pid     int
	pending syscall.Signal
	running bool
}

func configureSupervisedCommand(cmd *exec.Cmd) { cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true} }
func runSupervisedCommand(cmd *exec.Cmd, started func(int) error) error {
	originalPath := cmd.Path
	if originalPath == "" && len(cmd.Args) > 0 {
		originalPath = cmd.Args[0]
	}
	originalArgs := append([]string(nil), cmd.Args[1:]...)
	readyReader, readyWriter, err := os.Pipe()
	if err != nil {
		return err
	}
	gateFD := 3 + len(cmd.ExtraFiles)
	gateScript := fmt.Sprintf("IFS= read -r ready <&%d || exit 1; exec %d<&-; exec \"$@\"", gateFD, gateFD)
	cmd.Path = "/bin/sh"
	cmd.Args = append([]string{"sh", "-c", gateScript, "brera-build-lock-gate", originalPath}, originalArgs...)
	cmd.ExtraFiles = append(cmd.ExtraFiles, readyReader)
	err = cmd.Start()
	if err != nil {
		_ = readyReader.Close()
		_ = readyWriter.Close()
		return err
	}
	_ = readyReader.Close()
	if started != nil {
		if err := started(cmd.Process.Pid); err != nil {
			_ = readyWriter.Close()
			_ = syscall.Kill(-cmd.Process.Pid, syscall.SIGKILL)
			_ = cmd.Wait()
			return err
		}
	}
	if _, err := readyWriter.WriteString("ready\n"); err != nil {
		_ = readyWriter.Close()
		_ = syscall.Kill(-cmd.Process.Pid, syscall.SIGKILL)
		_ = cmd.Wait()
		return err
	}
	_ = readyWriter.Close()
	supervisedCommandState.Lock()
	supervisedCommandState.pid = cmd.Process.Pid
	supervisedCommandState.running = true
	if supervisedCommandState.pending != 0 {
		_ = syscall.Kill(-cmd.Process.Pid, supervisedCommandState.pending)
		go escalateSupervisedCommand(cmd.Process.Pid)
	}
	supervisedCommandState.Unlock()
	defer func() {
		supervisedCommandState.Lock()
		supervisedCommandState.pid = 0
		supervisedCommandState.Unlock()
	}()
	err = cmd.Wait()
	supervisedCommandState.Lock()
	supervisedCommandState.running = false
	supervisedCommandState.Unlock()
	group := -cmd.Process.Pid
	_ = syscall.Kill(group, syscall.SIGTERM)
	if !waitProcessGroupGone(group, 500*time.Millisecond) {
		_ = syscall.Kill(group, syscall.SIGKILL)
		waitProcessGroupGone(group, 0)
	}
	return err
}

func escalateSupervisedCommand(pid int) {
	time.Sleep(500 * time.Millisecond)
	supervisedCommandState.Lock()
	if supervisedCommandState.pid == pid && supervisedCommandState.running {
		_ = syscall.Kill(-pid, syscall.SIGKILL)
	}
	supervisedCommandState.Unlock()
}

func waitProcessGroupGone(group int, timeout time.Duration) bool {
	isGone := func() bool { return !processGroupHasLiveMembers(group) }
	if timeout <= 0 {
		for {
			if isGone() {
				return true
			}
			time.Sleep(25 * time.Millisecond)
		}
	}
	deadline := time.Now().Add(timeout)
	for time.Now().Before(deadline) {
		if isGone() {
			return true
		}
		time.Sleep(10 * time.Millisecond)
	}
	return isGone()
}

func processGroupHasLiveMembers(group int) bool {
	if err := syscall.Kill(group, 0); err == syscall.ESRCH {
		return false
	} else if err != nil {
		return true
	}
	if _, err := os.Stat("/proc"); err != nil {
		return true
	}
	wanted := strconv.Itoa(-group)
	paths, err := filepath.Glob("/proc/[0-9]*/stat")
	if err != nil {
		return true
	}
	observed := false
	for _, path := range paths {
		data, err := os.ReadFile(path)
		if err != nil {
			continue
		}
		line := string(data)
		index := strings.LastIndexByte(line, ')')
		if index < 0 {
			continue
		}
		fields := strings.Fields(line[index+2:])
		if len(fields) < 3 || fields[2] != wanted {
			continue
		}
		observed = true
		if fields[0] != "Z" {
			return true
		}
	}
	return !observed && syscall.Kill(group, 0) != syscall.ESRCH
}
func commandExitCode(err error) (int, bool) {
	if exit, ok := err.(*exec.ExitError); ok {
		if status, ok := exit.Sys().(syscall.WaitStatus); ok && status.Signaled() {
			return 128 + int(status.Signal()), true
		}
		return exit.ExitCode(), true
	}
	return 0, false
}
