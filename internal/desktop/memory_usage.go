package desktop

import (
	"errors"
	"math"
	"strings"
)

const memorySnapshotAttempts = 3

var (
	errMemoryUsageUnsupported = errors.New("memory usage is unsupported")
	errMemoryUsageCancelled   = errors.New("memory usage request was cancelled")
	errMemoryTreeChanged      = errors.New("process tree changed during memory measurement")
)

type memoryProcess struct {
	pid           int
	parentPID     int
	startTime     uint64
	residentBytes uint64
	image         string
}

func processTree(snapshot []memoryProcess, rootPID int) ([]memoryProcess, error) {
	byPID := make(map[int]memoryProcess, len(snapshot))
	children := make(map[int][]memoryProcess, len(snapshot))
	for _, process := range snapshot {
		if process.pid <= 0 {
			return nil, errors.New("invalid process id in process snapshot")
		}
		if _, exists := byPID[process.pid]; exists {
			return nil, errors.New("duplicate process id in process snapshot")
		}
		byPID[process.pid] = process
		children[process.parentPID] = append(children[process.parentPID], process)
	}
	root, exists := byPID[rootPID]
	if !exists {
		return nil, errors.New("current process is missing from process snapshot")
	}

	tree := make([]memoryProcess, 0, len(snapshot))
	queue := []memoryProcess{root}
	seen := make(map[int]struct{}, len(snapshot))
	for len(queue) > 0 {
		process := queue[0]
		queue = queue[1:]
		if _, exists := seen[process.pid]; exists {
			continue
		}
		seen[process.pid] = struct{}{}
		tree = append(tree, process)
		queue = append(queue, children[process.pid]...)
	}
	return tree, nil
}

func stableProcessTree(first, second []memoryProcess, rootPID int) ([]memoryProcess, bool, error) {
	firstTree, err := processTree(first, rootPID)
	if err != nil {
		return nil, false, err
	}
	secondTree, err := processTree(second, rootPID)
	if err != nil {
		return nil, false, err
	}
	if len(firstTree) != len(secondTree) {
		return nil, false, nil
	}
	firstByPID := make(map[int]memoryProcess, len(firstTree))
	for _, process := range firstTree {
		firstByPID[process.pid] = process
	}
	for _, process := range secondTree {
		previous, exists := firstByPID[process.pid]
		if !exists || previous.parentPID != process.parentPID || previous.startTime != process.startTime {
			return nil, false, nil
		}
	}
	for _, process := range secondTree {
		if process.pid == rootPID {
			continue
		}
		parent, exists := firstByPID[process.parentPID]
		if !exists || process.startTime < parent.startTime {
			return nil, false, errMemoryUsageUnsupported
		}
	}
	return secondTree, true, nil
}

// Shared resident pages are counted once per process, matching RSS/working-set totals.
func sumProcessMemory(tree []memoryProcess) (int64, error) {
	var total uint64
	for _, process := range tree {
		if process.residentBytes > math.MaxInt64-total {
			return 0, errors.New("process memory total exceeds int64")
		}
		total += process.residentBytes
	}
	return int64(total), nil
}

func sharedExecutableProfile(snapshot []memoryProcess, rootPID int, executableBase string) bool {
	for _, process := range snapshot {
		if process.pid != rootPID && strings.EqualFold(process.image, executableBase) {
			return true
		}
	}
	return false
}
