package main

import (
	"encoding/json"
	"flag"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestOwnerIdentityRequiresStartTime(t *testing.T) {
	alive, known := ownerIdentityStatus(owner{PID: os.Getpid(), HelperPID: 999999999})
	if alive || known {
		t.Fatalf("owner without a start time = alive=%v known=%v", alive, known)
	}
}

func TestTryReportsExpiredUnknownOwner(t *testing.T) {
	path := filepath.Join(t.TempDir(), ".build-lock")
	metadata, err := json.Marshal(owner{Version: 1, PID: os.Getpid(), HelperPID: os.Getpid(), Token: "existing"})
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, metadata, 0o600); err != nil {
		t.Fatal(err)
	}
	old := time.Now().Add(-time.Hour)
	if err := os.Chtimes(path, old, old); err != nil {
		t.Fatal(err)
	}
	cmd := exec.Command(os.Args[0], "-test.run=^TestBuildLockHelper$", "--", "--lock", path, "--token", "test", "--try", "--unknown-owner-grace-ms", "1000")
	cmd.Env = append(os.Environ(), "BRERA_TEST_BUILD_LOCK_HELPER=1")
	output, err := cmd.CombinedOutput()
	if err == nil || !strings.Contains(string(output), "owner identity requires manual recovery") {
		t.Fatalf("unknown owner returned %v: %s", err, output)
	}
	if got, err := os.ReadFile(path); err != nil || string(got) != string(metadata) {
		t.Fatalf("unknown owner changed: %q, %v", got, err)
	}
}

func TestBuildLockHelper(t *testing.T) {
	if os.Getenv("BRERA_TEST_BUILD_LOCK_HELPER") != "1" {
		return
	}
	for i, arg := range os.Args {
		if arg == "--" {
			os.Args = append([]string{os.Args[0]}, os.Args[i+1:]...)
			flag.CommandLine = flag.NewFlagSet(os.Args[0], flag.ExitOnError)
			main()
			os.Exit(0)
		}
	}
	t.Fatal("missing helper arguments")
}

func TestSupervisorRejectsMalformedMetadata(t *testing.T) {
	path := filepath.Join(t.TempDir(), ".build-lock")
	metadata := []byte("{\"pid\":-1}\n")
	if err := os.WriteFile(path, metadata, 0o600); err != nil {
		t.Fatal(err)
	}
	cmd := exec.Command(os.Args[0], "-test.run=^TestBuildLockHelper$", "--", "--lock", path, "--token", "test", "--try")
	cmd.Env = append(os.Environ(), "BRERA_TEST_BUILD_LOCK_HELPER=1")
	output, err := cmd.CombinedOutput()
	if err == nil || !strings.Contains(string(output), "metadata requires manual recovery") {
		t.Fatalf("invalid metadata returned %v: %s", err, output)
	}
	if got, err := os.ReadFile(path); err != nil || string(got) != string(metadata) {
		t.Fatalf("invalid metadata changed: %q, %v", got, err)
	}
}

func TestSupervisorPreservesLiveOrUnverifiableOwner(t *testing.T) {
	start := processStartTime(os.Getpid())
	if start == "" {
		t.Skip("process start identity is unavailable")
	}
	for _, helperStart := range []string{start, ""} {
		path := filepath.Join(t.TempDir(), ".build-lock")
		metadata, err := json.Marshal(owner{
			Version:         1,
			PID:             os.Getpid(),
			StartTime:       start,
			HelperPID:       os.Getpid(),
			HelperStartTime: helperStart,
			Scope:           processScope(),
			Token:           "existing",
		})
		if err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, metadata, 0o600); err != nil {
			t.Fatal(err)
		}
		cmd := exec.Command(os.Args[0], "-test.run=^TestBuildLockHelper$", "--", "--lock", path, "--token", "test", "--try")
		cmd.Env = append(os.Environ(), "BRERA_TEST_BUILD_LOCK_HELPER=1")
		output, err := cmd.CombinedOutput()
		if err != nil || strings.TrimSpace(string(output)) != "busy" {
			t.Fatalf("live owner returned %v: %s", err, output)
		}
		if got, err := os.ReadFile(path); err != nil || string(got) != string(metadata) {
			t.Fatalf("live owner changed: %q, %v", got, err)
		}
	}
}
