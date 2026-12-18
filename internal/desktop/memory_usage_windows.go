//go:build windows

package desktop

import (
	"errors"
	"fmt"
	"math"
	"os"
	"path/filepath"
	"strings"
	"syscall"
	"unsafe"
)

const (
	toolhelpSnapshotProcess               = 0x00000002
	processQueryInformation               = 0x0400
	processVMRead                         = 0x0010
	errorNoMoreFiles        syscall.Errno = 18
	errorInvalidParameter   syscall.Errno = 87
)

type processEntry32 struct {
	size            uint32
	usage           uint32
	processID       uint32
	defaultHeapID   uintptr
	moduleID        uint32
	threads         uint32
	parentProcessID uint32
	priorityBase    int32
	flags           uint32
	exeFile         [260]uint16
}

type processMemoryCounters struct {
	cb                         uint32
	pageFaultCount             uint32
	peakWorkingSetSize         uintptr
	workingSetSize             uintptr
	quotaPeakPagedPoolUsage    uintptr
	quotaPagedPoolUsage        uintptr
	quotaPeakNonPagedPoolUsage uintptr
	quotaNonPagedPoolUsage     uintptr
	pagefileUsage              uintptr
	peakPagefileUsage          uintptr
}

type windowsProcessAPI struct {
	createSnapshot *syscall.LazyProc
	processFirst   *syscall.LazyProc
	processNext    *syscall.LazyProc
	getMemoryInfo  *syscall.LazyProc
}

func processMemoryUsage(current func() bool) (int64, error) {
	api := windowsProcessAPI{
		createSnapshot: syscall.NewLazyDLL("kernel32.dll").NewProc("CreateToolhelp32Snapshot"),
		processFirst:   syscall.NewLazyDLL("kernel32.dll").NewProc("Process32FirstW"),
		processNext:    syscall.NewLazyDLL("kernel32.dll").NewProc("Process32NextW"),
		getMemoryInfo:  syscall.NewLazyDLL("psapi.dll").NewProc("GetProcessMemoryInfo"),
	}
	for range memorySnapshotAttempts {
		if !current() {
			return 0, errMemoryUsageCancelled
		}
		first, err := readWindowsProcessSnapshot(api, current)
		if err != nil {
			return 0, err
		}
		if sharedWebViewProfile(first, os.Getpid()) {
			return 0, errMemoryUsageUnsupported
		}
		firstTree, err := processTree(first, os.Getpid())
		if err != nil {
			return 0, err
		}
		for index := range firstTree {
			if err := readWindowsProcessMetrics(api, &firstTree[index]); err != nil {
				if errors.Is(err, errorInvalidParameter) && !windowsProcessPresent(api, firstTree[index].pid) {
					firstTree = nil
					break
				}
				return 0, fmt.Errorf("read process %d memory: %w", firstTree[index].pid, err)
			}
		}
		if firstTree == nil {
			continue
		}
		second, err := readWindowsProcessSnapshot(api, current)
		if err != nil {
			return 0, err
		}
		if sharedWebViewProfile(second, os.Getpid()) {
			return 0, errMemoryUsageUnsupported
		}
		secondTree, err := processTree(second, os.Getpid())
		if err != nil {
			return 0, err
		}
		for index := range secondTree {
			if err := readWindowsProcessMetrics(api, &secondTree[index]); err != nil {
				if errors.Is(err, errorInvalidParameter) && !windowsProcessPresent(api, secondTree[index].pid) {
					secondTree = nil
					break
				}
				return 0, fmt.Errorf("read process %d memory: %w", secondTree[index].pid, err)
			}
		}
		if secondTree == nil {
			continue
		}
		tree, stable, err := stableProcessTree(firstTree, secondTree, os.Getpid())
		if err != nil {
			return 0, err
		}
		if !stable {
			continue
		}
		ownedWebView := false
		for _, process := range tree {
			if process.pid != os.Getpid() && strings.EqualFold(process.image, "msedgewebview2.exe") {
				ownedWebView = true
				break
			}
		}
		if !ownedWebView {
			return 0, errMemoryUsageUnsupported
		}
		if !current() {
			return 0, errMemoryUsageCancelled
		}
		return sumProcessMemory(tree)
	}
	return 0, errMemoryTreeChanged
}

func readWindowsProcessSnapshot(api windowsProcessAPI, current func() bool) ([]memoryProcess, error) {
	handle, _, callErr := api.createSnapshot.Call(toolhelpSnapshotProcess, 0)
	if handle == ^uintptr(0) {
		return nil, fmt.Errorf("create process snapshot: %w", callErr)
	}
	defer syscall.CloseHandle(syscall.Handle(handle))
	entry := processEntry32{size: uint32(unsafe.Sizeof(processEntry32{}))}
	result, _, callErr := api.processFirst.Call(handle, uintptr(unsafe.Pointer(&entry)))
	if result == 0 {
		if errors.Is(callErr, errorNoMoreFiles) {
			return nil, errors.New("process snapshot is empty")
		}
		return nil, fmt.Errorf("read process snapshot: %w", callErr)
	}
	processes := make([]memoryProcess, 0, 32)
	for {
		if !current() {
			return nil, errMemoryUsageCancelled
		}
		if entry.processID != 0 {
			processes = append(processes, memoryProcess{
				pid:       int(entry.processID),
				parentPID: int(entry.parentProcessID),
				image:     syscall.UTF16ToString(entry.exeFile[:]),
			})
		}
		result, _, callErr = api.processNext.Call(handle, uintptr(unsafe.Pointer(&entry)))
		if result != 0 {
			continue
		}
		if errors.Is(callErr, errorNoMoreFiles) {
			return processes, nil
		}
		return nil, fmt.Errorf("read process snapshot: %w", callErr)
	}
}

func readWindowsProcessMetrics(api windowsProcessAPI, process *memoryProcess) error {
	handle, err := syscall.OpenProcess(processQueryInformation|processVMRead, false, uint32(process.pid))
	if err != nil {
		return err
	}
	defer syscall.CloseHandle(handle)
	var created, exited, kernel, user syscall.Filetime
	if err := syscall.GetProcessTimes(handle, &created, &exited, &kernel, &user); err != nil {
		return err
	}
	var counters processMemoryCounters
	counters.cb = uint32(unsafe.Sizeof(counters))
	result, _, callErr := api.getMemoryInfo.Call(
		uintptr(handle),
		uintptr(unsafe.Pointer(&counters)),
		uintptr(counters.cb),
	)
	if result == 0 {
		return callErr
	}
	resident := uint64(counters.workingSetSize)
	if resident > math.MaxInt64 {
		return errors.New("process working set exceeds int64")
	}
	process.startTime = uint64(created.HighDateTime)<<32 | uint64(created.LowDateTime)
	process.residentBytes = resident
	return nil
}

func windowsProcessPresent(api windowsProcessAPI, pid int) bool {
	processes, err := readWindowsProcessSnapshot(api, func() bool { return true })
	if err != nil {
		return true
	}
	for _, process := range processes {
		if process.pid == pid {
			return true
		}
	}
	return false
}

func sharedWebViewProfile(processes []memoryProcess, rootPID int) bool {
	executable, err := os.Executable()
	if err != nil {
		return true
	}
	base := filepath.Base(executable)
	return sharedExecutableProfile(processes, rootPID, base)
}
