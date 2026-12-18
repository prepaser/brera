//go:build !windows

package main

import (
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"syscall"
	"testing"
	"time"
)

func TestCommandExitCode(t *testing.T) {
	for _, test := range []struct {
		command string
		want    int
	}{
		{"exit 7", 7},
		{"kill -INT $$", 128 + int(syscall.SIGINT)},
		{"kill -TERM $$", 128 + int(syscall.SIGTERM)},
	} {
		err := exec.Command("/bin/sh", "-c", test.command).Run()
		if got, ok := commandExitCode(err); !ok || got != test.want {
			t.Errorf("%q: got %d, %v from %v; want %d", test.command, got, ok, err, test.want)
		}
	}
}

func TestSupervisedCommandWaitsForMetadataBarrier(t *testing.T) {
	directory := t.TempDir()
	marker := filepath.Join(directory, "started")
	cmd := exec.Command("/bin/sh", "-c", "printf started > \"$1\"", "marker-test", marker)
	configureSupervisedCommand(cmd)
	callbackEntered := make(chan struct{})
	releaseCallback := make(chan struct{})
	result := make(chan error, 1)
	go func() {
		result <- runSupervisedCommand(cmd, func(int) error {
			close(callbackEntered)
			<-releaseCallback
			return nil
		})
	}()
	<-callbackEntered
	time.Sleep(50 * time.Millisecond)
	_, earlyErr := os.Stat(marker)
	close(releaseCallback)
	if err := <-result; err != nil {
		t.Fatalf("supervised command failed: %v", err)
	}
	if !errors.Is(earlyErr, os.ErrNotExist) {
		t.Fatalf("supervised command ran before metadata callback: %v", earlyErr)
	}
	if _, err := os.Stat(marker); err != nil {
		t.Fatalf("supervised command did not run after metadata callback: %v", err)
	}
}

func TestSupervisedCommandMetadataFailureDoesNotRunAction(t *testing.T) {
	marker := filepath.Join(t.TempDir(), "started")
	cmd := exec.Command("/bin/sh", "-c", "printf started > \"$1\"", "marker-test", marker)
	configureSupervisedCommand(cmd)
	want := errors.New("metadata failure")
	if err := runSupervisedCommand(cmd, func(int) error {
		time.Sleep(50 * time.Millisecond)
		return want
	}); !errors.Is(err, want) {
		t.Fatalf("metadata failure = %v, want %v", err, want)
	}
	if _, err := os.Stat(marker); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("supervised action ran after metadata failure: %v", err)
	}
}
