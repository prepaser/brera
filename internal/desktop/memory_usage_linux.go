//go:build linux

package desktop

import (
	"errors"
	"fmt"
	"io/fs"
	"math"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
)

func processMemoryUsage(current func() bool) (int64, error) {
	for range memorySnapshotAttempts {
		if !current() {
			return 0, errMemoryUsageCancelled
		}
		first, err := readLinuxProcessSnapshot("/proc", current, linuxProcessStatus, uint64(os.Getpagesize()))
		if err != nil {
			return 0, err
		}
		second, err := readLinuxProcessSnapshot("/proc", current, linuxProcessStatus, uint64(os.Getpagesize()))
		if err != nil {
			return 0, err
		}
		tree, stable, err := stableProcessTree(first, second, os.Getpid())
		if err != nil {
			return 0, err
		}
		if !stable {
			continue
		}
		if !current() {
			return 0, errMemoryUsageCancelled
		}
		return sumProcessMemory(tree)
	}
	return 0, errMemoryTreeChanged
}

func readLinuxProcessSnapshot(procRoot string, current func() bool, processStatus func(int) (bool, error), pageSize uint64) ([]memoryProcess, error) {
	entries, err := os.ReadDir(procRoot)
	if err != nil {
		return nil, fmt.Errorf("read process snapshot: %w", err)
	}
	processes := make([]memoryProcess, 0, len(entries))
	for _, entry := range entries {
		if !current() {
			return nil, errMemoryUsageCancelled
		}
		pid, err := strconv.Atoi(entry.Name())
		if err != nil || pid <= 0 || !entry.IsDir() {
			continue
		}
		data, err := os.ReadFile(filepath.Join(procRoot, entry.Name(), "stat"))
		if err != nil {
			if errors.Is(err, fs.ErrNotExist) {
				alive, statusErr := processStatus(pid)
				if statusErr != nil {
					return nil, fmt.Errorf("verify process %d after /proc disappearance: %w", pid, statusErr)
				}
				if !alive {
					continue
				}
			}
			return nil, fmt.Errorf("read /proc/%d/stat: %w", pid, err)
		}
		process, err := parseLinuxProcessStat(pid, string(data), pageSize)
		if err != nil {
			return nil, fmt.Errorf("parse /proc/%d/stat: %w", pid, err)
		}
		processes = append(processes, process)
	}
	return processes, nil
}

func parseLinuxProcessStat(pid int, stat string, pageSize uint64) (memoryProcess, error) {
	if pageSize == 0 {
		return memoryProcess{}, errors.New("invalid page size")
	}
	closeParen := strings.LastIndexByte(stat, ')')
	if closeParen < 0 || closeParen+1 >= len(stat) {
		return memoryProcess{}, errors.New("malformed process stat")
	}
	fields := strings.Fields(stat[closeParen+1:])
	if len(fields) <= 21 {
		return memoryProcess{}, errors.New("truncated process stat")
	}
	parentPID, err := strconv.Atoi(fields[1])
	if err != nil || parentPID < 0 {
		return memoryProcess{}, errors.New("invalid parent process id")
	}
	startTime, err := strconv.ParseUint(fields[19], 10, 64)
	if err != nil {
		return memoryProcess{}, errors.New("invalid process start time")
	}
	residentPages, err := strconv.ParseInt(fields[21], 10, 64)
	if err != nil || residentPages < 0 {
		return memoryProcess{}, errors.New("invalid resident page count")
	}
	if uint64(residentPages) > math.MaxInt64/pageSize {
		return memoryProcess{}, errors.New("process resident memory exceeds int64")
	}
	return memoryProcess{
		pid:           pid,
		parentPID:     parentPID,
		startTime:     startTime,
		residentBytes: uint64(residentPages) * pageSize,
	}, nil
}

func linuxProcessStatus(pid int) (bool, error) {
	err := syscall.Kill(pid, 0)
	switch {
	case err == nil, errors.Is(err, syscall.EPERM):
		return true, nil
	case errors.Is(err, syscall.ESRCH):
		return false, nil
	default:
		return false, err
	}
}
