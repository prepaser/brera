//go:build !windows

package main

import (
	"os"
	"os/exec"
	"syscall"
)

func forwardSupervisedSignal(_ *exec.Cmd, signal os.Signal) {
	if value, ok := signal.(syscall.Signal); ok {
		supervisedCommandState.Lock()
		first := supervisedCommandState.pending == 0
		supervisedCommandState.pending = value
		if supervisedCommandState.pid != 0 {
			_ = syscall.Kill(-supervisedCommandState.pid, value)
			if first {
				go escalateSupervisedCommand(supervisedCommandState.pid)
			}
		}
		supervisedCommandState.Unlock()
	}
}
