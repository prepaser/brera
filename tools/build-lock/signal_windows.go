//go:build windows

package main

import (
	"os"
	"os/exec"
)

func forwardSupervisedSignal(cmd *exec.Cmd, signal os.Signal) {
	_ = cmd
	_ = signal
	supervisedJobState.Lock()
	supervisedJobState.pending = true
	job := supervisedJobState.handle
	if job != 0 {
		_ = terminateSupervisedJob(job)
	}
	supervisedJobState.Unlock()
}
