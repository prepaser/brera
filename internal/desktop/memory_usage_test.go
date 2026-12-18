package desktop

import (
	"errors"
	"math"
	"testing"
)

func TestStableProcessTreeRejectsReusedParentPID(t *testing.T) {
	snapshot := []memoryProcess{
		{pid: 1, parentPID: 0, startTime: 200, residentBytes: 10},
		{pid: 2, parentPID: 1, startTime: 100, residentBytes: 1000, image: "msedgewebview2.exe"},
	}
	if _, stable, err := stableProcessTree(snapshot, snapshot, 1); stable || !errors.Is(err, errMemoryUsageUnsupported) {
		t.Fatalf("accepted a child older than its current parent: stable=%v err=%v", stable, err)
	}
}

func TestProcessTreeIncludesOnlyUniqueDescendants(t *testing.T) {
	snapshot := []memoryProcess{
		{pid: 10, parentPID: 9, startTime: 10, residentBytes: 128},
		{pid: 1, parentPID: 0, startTime: 1, residentBytes: 64},
		{pid: 2, parentPID: 1, startTime: 2, residentBytes: 32},
		{pid: 3, parentPID: 2, startTime: 3, residentBytes: 16},
		{pid: 4, parentPID: 0, startTime: 4, residentBytes: 8},
	}
	tree, err := processTree(snapshot, 1)
	if err != nil {
		t.Fatal(err)
	}
	if len(tree) != 3 {
		t.Fatalf("process tree has %d entries, want root and two descendants", len(tree))
	}
	bytes, err := sumProcessMemory(tree)
	if err != nil || bytes != 112 {
		t.Fatalf("process memory = %d, %v; want 112", bytes, err)
	}
}

func TestStableProcessTreeRejectsPIDReuseAndParentChanges(t *testing.T) {
	first := []memoryProcess{
		{pid: 1, parentPID: 0, startTime: 11},
		{pid: 2, parentPID: 1, startTime: 22},
	}
	for _, second := range [][]memoryProcess{
		{{pid: 1, parentPID: 0, startTime: 11}, {pid: 2, parentPID: 1, startTime: 23}},
		{{pid: 1, parentPID: 0, startTime: 11}, {pid: 2, parentPID: 3, startTime: 22}, {pid: 3, parentPID: 1, startTime: 33}},
	} {
		if _, stable, err := stableProcessTree(first, second, 1); err != nil || stable {
			t.Fatalf("accepted unstable process tree: stable=%v err=%v", stable, err)
		}
	}
}

func TestProcessTreeRejectsDuplicatePIDsAndOverflow(t *testing.T) {
	if _, err := processTree([]memoryProcess{{pid: 1}, {pid: 1}}, 1); err == nil {
		t.Fatal("accepted duplicate process ids")
	}
	if _, err := sumProcessMemory([]memoryProcess{{residentBytes: math.MaxInt64}, {residentBytes: 1}}); err == nil {
		t.Fatal("accepted a process memory total larger than int64")
	}
}

func TestSharedExecutableProfileIsAmbiguous(t *testing.T) {
	snapshot := []memoryProcess{
		{pid: 1, image: "brera.exe"},
		{pid: 2, image: "msedgewebview2.exe"},
	}
	if sharedExecutableProfile(snapshot, 1, "Brera.exe") {
		t.Fatal("reported a shared profile without a second host")
	}
	snapshot = append(snapshot, memoryProcess{pid: 3, image: "BRERA.EXE"})
	if !sharedExecutableProfile(snapshot, 1, "brera.exe") {
		t.Fatal("missed the same-basename WebView2 profile")
	}
}
