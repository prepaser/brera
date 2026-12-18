//go:build windows

package main

import (
	"errors"
	"fmt"
	"os"
	"os/exec"
	"sync"
	"syscall"
	"time"
	"unsafe"
)

const (
	createSuspended            = 0x00000004
	jobObjectExtendedLimitInfo = 9
	jobObjectBasicAccounting   = 1
	jobObjectLimitKillOnClose  = 0x00002000
	toolhelpSnapshotThread     = 0x00000004
	threadSuspendResume        = 0x0002
	processTerminate           = 0x0001
	processSetQuota            = 0x0100
	invalidThreadSuspendCount  = 0xffffffff
	jobTerminationExitCode     = 1
)

var (
	windowsKernel32           = syscall.NewLazyDLL("kernel32.dll")
	createJobObject           = windowsKernel32.NewProc("CreateJobObjectW")
	setInformationJobObject   = windowsKernel32.NewProc("SetInformationJobObject")
	assignProcessToJobObject  = windowsKernel32.NewProc("AssignProcessToJobObject")
	terminateJobObject        = windowsKernel32.NewProc("TerminateJobObject")
	queryInformationJobObject = windowsKernel32.NewProc("QueryInformationJobObject")
	createToolhelp32Snapshot  = windowsKernel32.NewProc("CreateToolhelp32Snapshot")
	thread32First             = windowsKernel32.NewProc("Thread32First")
	thread32Next              = windowsKernel32.NewProc("Thread32Next")
	openThread                = windowsKernel32.NewProc("OpenThread")
	resumeThread              = windowsKernel32.NewProc("ResumeThread")
)

type jobObjectBasicLimitInformation struct {
	perProcessUserTimeLimit int64
	perJobUserTimeLimit     int64
	limitFlags              uint32
	minimumWorkingSetSize   uintptr
	maximumWorkingSetSize   uintptr
	activeProcessLimit      uint32
	affinity                uintptr
	priorityClass           uint32
	schedulingClass         uint32
}

type jobObjectExtendedLimitInformation struct {
	basicLimitInformation jobObjectBasicLimitInformation
	ioCountersPadding     [8 - unsafe.Sizeof(uintptr(0))]byte
	ioCounters            [6]uint64
	processMemoryLimit    uintptr
	jobMemoryLimit        uintptr
	peakProcessMemoryUsed uintptr
	peakJobMemoryUsed     uintptr
}

type jobObjectBasicAccountingInformation struct {
	totalUserTime             int64
	totalKernelTime           int64
	thisPeriodTotalUserTime   int64
	thisPeriodTotalKernelTime int64
	totalPageFaultCount       uint32
	totalProcesses            uint32
	activeProcesses           uint32
	totalTerminatedProcesses  uint32
}

type threadEntry32 struct {
	size           uint32
	usage          uint32
	threadID       uint32
	ownerProcessID uint32
	basePriority   int32
	deltaPriority  int32
	flags          uint32
}

const (
	pointerSize                           = int(unsafe.Sizeof(uintptr(0)))
	expectedExtendedLimitInformationSize  = 112 + (pointerSize-4)*8
	expectedExtendedLimitInformationIOOff = 48 + (pointerSize-4)*4
)

var (
	_ [expectedExtendedLimitInformationSize - int(unsafe.Sizeof(jobObjectExtendedLimitInformation{}))]byte
	_ [int(unsafe.Sizeof(jobObjectExtendedLimitInformation{})) - expectedExtendedLimitInformationSize]byte
	_ [expectedExtendedLimitInformationIOOff - int(unsafe.Offsetof(jobObjectExtendedLimitInformation{}.ioCounters))]byte
	_ [int(unsafe.Offsetof(jobObjectExtendedLimitInformation{}.ioCounters)) - expectedExtendedLimitInformationIOOff]byte
)

var supervisedJobState struct {
	sync.Mutex
	handle  syscall.Handle
	pending bool
}

func configureSupervisedCommand(cmd *exec.Cmd) {
	if cmd.SysProcAttr == nil {
		cmd.SysProcAttr = &syscall.SysProcAttr{}
	}
	cmd.SysProcAttr.CreationFlags |= createSuspended
}

func runSupervisedCommand(cmd *exec.Cmd, started func(int) error) error {
	configureSupervisedCommand(cmd)
	job, err := createSupervisedJob()
	if err != nil {
		return err
	}
	beginSupervisedJob(job)
	defer endSupervisedJob(job)

	if err := cmd.Start(); err != nil {
		return fmt.Errorf("start suspended command: %w", err)
	}
	if err := assignSupervisedProcess(job, cmd.Process.Pid); err != nil {
		return errors.Join(err, abortSupervisedCommand(cmd, job, false))
	}
	if started != nil {
		if err := started(cmd.Process.Pid); err != nil {
			return errors.Join(err, abortSupervisedCommand(cmd, job, true))
		}
	}
	if supervisedSignalPending() {
		return abortSupervisedCommand(cmd, job, true)
	}
	if err := resumeSupervisedProcess(cmd.Process.Pid); err != nil {
		return errors.Join(err, abortSupervisedCommand(cmd, job, true))
	}

	waitErr := cmd.Wait()
	cleanupErr := finishSupervisedJob(job)
	if cleanupErr != nil {
		return errors.Join(waitErr, cleanupErr)
	}
	return waitErr
}

func createSupervisedJob() (syscall.Handle, error) {
	result, _, callErr := createJobObject.Call(0, 0)
	if result == 0 {
		return 0, fmt.Errorf("create build job: %w", windowsCallError(callErr))
	}
	job := syscall.Handle(result)
	limits := jobObjectExtendedLimitInformation{}
	limits.basicLimitInformation.limitFlags = jobObjectLimitKillOnClose
	result, _, callErr = setInformationJobObject.Call(
		uintptr(job),
		jobObjectExtendedLimitInfo,
		uintptr(unsafe.Pointer(&limits)),
		unsafe.Sizeof(limits),
	)
	if result == 0 {
		_ = syscall.CloseHandle(job)
		return 0, fmt.Errorf("configure build job: %w", windowsCallError(callErr))
	}
	return job, nil
}

func assignSupervisedProcess(job syscall.Handle, pid int) error {
	process, err := syscall.OpenProcess(processSetQuota|processTerminate, false, uint32(pid))
	if err != nil {
		return fmt.Errorf("open suspended child: %w", err)
	}
	defer syscall.CloseHandle(process)
	result, _, callErr := assignProcessToJobObject.Call(uintptr(job), uintptr(process))
	if result == 0 {
		return fmt.Errorf("assign suspended child to build job: %w", windowsCallError(callErr))
	}
	return nil
}

func resumeSupervisedProcess(pid int) error {
	snapshot, _, callErr := createToolhelp32Snapshot.Call(toolhelpSnapshotThread, 0)
	if syscall.Handle(snapshot) == syscall.Handle(^uintptr(0)) {
		return fmt.Errorf("snapshot suspended child threads: %w", windowsCallError(callErr))
	}
	defer syscall.CloseHandle(syscall.Handle(snapshot))

	entry := threadEntry32{size: uint32(unsafe.Sizeof(threadEntry32{}))}
	result, _, callErr := thread32First.Call(snapshot, uintptr(unsafe.Pointer(&entry)))
	if result == 0 {
		return fmt.Errorf("find suspended child thread: %w", windowsCallError(callErr))
	}
	for {
		if entry.ownerProcessID == uint32(pid) {
			thread, err := openSupervisedThread(entry.threadID)
			if err == nil {
				defer syscall.CloseHandle(thread)
				return resumeSupervisedThread(thread)
			}
			return err
		}
		result, _, callErr = thread32Next.Call(snapshot, uintptr(unsafe.Pointer(&entry)))
		if result == 0 {
			return fmt.Errorf("find suspended child thread: %w", windowsCallError(callErr))
		}
	}
}

func openSupervisedThread(threadID uint32) (syscall.Handle, error) {
	result, _, callErr := openThread.Call(threadSuspendResume, 0, uintptr(threadID))
	if result == 0 {
		return 0, fmt.Errorf("open suspended child thread: %w", windowsCallError(callErr))
	}
	return syscall.Handle(result), nil
}

func resumeSupervisedThread(thread syscall.Handle) error {
	previous, _, callErr := resumeThread.Call(uintptr(thread))
	if uint32(previous) == invalidThreadSuspendCount {
		return fmt.Errorf("resume suspended child thread: %w", windowsCallError(callErr))
	}
	if previous == 0 {
		return errors.New("resume suspended child thread: thread was not suspended")
	}
	for previous > 1 {
		previous, _, callErr = resumeThread.Call(uintptr(thread))
		if uint32(previous) == invalidThreadSuspendCount {
			return fmt.Errorf("resume suspended child thread: %w", windowsCallError(callErr))
		}
	}
	return nil
}

func abortSupervisedCommand(cmd *exec.Cmd, job syscall.Handle, assigned bool) error {
	var cleanup []error
	var waitResult error
	if assigned {
		if err := finishSupervisedJob(job); err != nil {
			cleanup = append(cleanup, err)
		}
	} else if cmd.Process != nil {
		if err := cmd.Process.Kill(); err != nil {
			cleanup = append(cleanup, fmt.Errorf("kill suspended child: %w", err))
		}
	}
	if waitErr := cmd.Wait(); waitErr != nil {
		if _, ok := waitErr.(*exec.ExitError); !ok {
			cleanup = append(cleanup, fmt.Errorf("wait suspended child: %w", waitErr))
		} else {
			waitResult = waitErr
		}
	}
	if err := errors.Join(cleanup...); err != nil {
		return err
	}
	return waitResult
}

func finishSupervisedJob(job syscall.Handle) error {
	var firstErr error
	for {
		if err := terminateSupervisedJob(job); err != nil {
			if firstErr == nil {
				firstErr = err
				fmt.Fprintf(os.Stderr, "build job cleanup pending: %v\n", err)
			}
		}
		if err := waitSupervisedJobEmpty(job); err == nil {
			return firstErr
		} else if firstErr == nil {
			firstErr = err
			fmt.Fprintf(os.Stderr, "build job cleanup pending: %v\n", err)
		}
		time.Sleep(25 * time.Millisecond)
	}
}

func terminateSupervisedJob(job syscall.Handle) error {
	result, _, callErr := terminateJobObject.Call(uintptr(job), jobTerminationExitCode)
	if result == 0 {
		return fmt.Errorf("terminate build job: %w", windowsCallError(callErr))
	}
	return nil
}

func waitSupervisedJobEmpty(job syscall.Handle) error {
	for {
		var info jobObjectBasicAccountingInformation
		var returned uint32
		result, _, callErr := queryInformationJobObject.Call(
			uintptr(job),
			jobObjectBasicAccounting,
			uintptr(unsafe.Pointer(&info)),
			unsafe.Sizeof(info),
			uintptr(unsafe.Pointer(&returned)),
		)
		if result == 0 {
			return fmt.Errorf("query build job processes: %w", windowsCallError(callErr))
		}
		if info.activeProcesses == 0 {
			return nil
		}
		time.Sleep(10 * time.Millisecond)
	}
}

func beginSupervisedJob(job syscall.Handle) {
	supervisedJobState.Lock()
	supervisedJobState.handle = job
	supervisedJobState.Unlock()
}

func endSupervisedJob(job syscall.Handle) {
	supervisedJobState.Lock()
	if supervisedJobState.handle == job {
		supervisedJobState.handle = 0
		supervisedJobState.pending = false
	}
	supervisedJobState.Unlock()
	_ = syscall.CloseHandle(job)
}

func supervisedSignalPending() bool {
	supervisedJobState.Lock()
	pending := supervisedJobState.pending
	supervisedJobState.Unlock()
	return pending
}

func windowsCallError(err error) error {
	if err != nil && err != syscall.Errno(0) {
		return err
	}
	return syscall.EINVAL
}

func commandExitCode(err error) (int, bool) {
	if exit, ok := err.(*exec.ExitError); ok {
		return exit.ExitCode(), true
	}
	return 0, false
}
