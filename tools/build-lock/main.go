package main

import (
	"encoding/json"
	"flag"
	"fmt"
	"io"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"syscall"
	"time"
)

type owner struct {
	Version          int    `json:"version"`
	PID              int    `json:"pid"`
	StartTime        string `json:"startTime,omitempty"`
	HelperPID        int    `json:"helperPid,omitempty"`
	HelperStartTime  string `json:"helperStartTime,omitempty"`
	CommandPID       int    `json:"commandPid,omitempty"`
	CommandStartTime string `json:"commandStartTime,omitempty"`
	Scope            string `json:"scope,omitempty"`
	Token            string `json:"token"`
	CreatedAt        int64  `json:"createdAt"`
}

type releaseIntent struct {
	Token string `json:"token"`
}

const unknownOwnerGrace = 15 * time.Minute

func publishOwner(path string, data []byte, exclusive bool) error {
	temporary, err := os.CreateTemp(filepath.Dir(path), ".brera-build-lock-owner-*.tmp")
	if err != nil {
		return err
	}
	temporaryPath := temporary.Name()
	cleanup := func() {
		_ = temporary.Close()
		_ = os.Remove(temporaryPath)
	}
	if _, err := temporary.Write(append(data, '\n')); err != nil {
		cleanup()
		return err
	}
	if err := temporary.Sync(); err != nil {
		cleanup()
		return err
	}
	if err := temporary.Close(); err != nil {
		_ = os.Remove(temporaryPath)
		return err
	}
	if exclusive {
		err = os.Link(temporaryPath, path)
	} else {
		err = os.Rename(temporaryPath, path)
	}
	if err != nil {
		_ = os.Remove(temporaryPath)
		return err
	}
	_ = os.Remove(temporaryPath)
	return nil
}

func releaseRequested(path, token string) bool {
	data, err := os.ReadFile(path + ".release")
	if err != nil {
		return false
	}
	var marker releaseIntent
	return json.Unmarshal(data, &marker) == nil && marker.Token == token
}

func main() {
	path := flag.String("lock", "", "lock file")
	token := flag.String("token", "", "owner token")
	graceMs := flag.Int64("unknown-owner-grace-ms", int64(unknownOwnerGrace/time.Millisecond), "unknown owner grace period in milliseconds")
	tryOnly := flag.Bool("try", false, "do not wait for an occupied lock")
	runCommand := flag.Bool("run", false, "run the remaining arguments while holding the lock")
	ownerPID := flag.Int("owner-pid", 0, "process responsible for the protected action")
	flag.Parse()
	if *path == "" || *token == "" {
		fmt.Fprintln(os.Stderr, "usage: build-lock --lock PATH --token TOKEN")
		os.Exit(2)
	}
	protectedPID := *ownerPID
	if protectedPID <= 0 {
		protectedPID = os.Getppid()
	}
	entry := owner{
		Version:         1,
		PID:             protectedPID,
		StartTime:       processStartTime(protectedPID),
		HelperPID:       os.Getpid(),
		HelperStartTime: processStartTime(os.Getpid()),
		Scope:           processScope(),
		Token:           *token,
		CreatedAt:       time.Now().UnixMilli(),
	}
	data, _ := json.Marshal(entry)
	guardPath := *path + ".guard"

retry:
	guard, err := os.OpenFile(guardPath, os.O_CREATE|os.O_RDWR, 0o600)
	if err != nil {
		fmt.Fprintf(os.Stderr, "open guard: %v\n", err)
		os.Exit(1)
	}
	if err := lockFile(guard, *tryOnly); err != nil {
		if *tryOnly && isLockBusy(err) {
			fmt.Println("busy")
			os.Exit(0)
		}
		fmt.Fprintf(os.Stderr, "lock: %v\n", err)
		os.Exit(1)
	}
	if metadata, readErr := os.ReadFile(*path); readErr == nil {
		if len(metadata) == 0 {
			_ = unlockFile(guard)
			_ = guard.Close()
			fmt.Fprintf(os.Stderr, "build lock metadata requires manual recovery: %s\n", *path)
			os.Exit(1)
		}
		var current owner
		if json.Unmarshal(metadata, &current) != nil {
			_ = unlockFile(guard)
			_ = guard.Close()
			fmt.Fprintf(os.Stderr, "build lock metadata requires manual recovery: %s\n", *path)
			os.Exit(1)
		}
		if current.Version != 1 || current.PID <= 0 || current.HelperPID <= 0 || current.Token == "" {
			_ = unlockFile(guard)
			_ = guard.Close()
			fmt.Fprintf(os.Stderr, "build lock metadata requires manual recovery: %s\n", *path)
			os.Exit(1)
		}
		alive, known := ownerIdentityStatus(current)
		if releaseRequested(*path, current.Token) {
			helperAlive, helperKnown := processIdentityStatus(current.HelperPID, current.HelperStartTime)
			commandAlive, commandKnown := processIdentityStatus(current.CommandPID, current.CommandStartTime)
			if helperKnown && !helperAlive && commandKnown && !commandAlive {
				alive, known = false, true
			}
		}
		if !known {
			info, statErr := os.Stat(*path)
			if statErr == nil && time.Since(info.ModTime()) >= time.Duration(*graceMs)*time.Millisecond {
				_ = unlockFile(guard)
				_ = guard.Close()
				fmt.Fprintf(os.Stderr, "build lock owner identity requires manual recovery: %s\n", *path)
				os.Exit(1)
			}
			if *tryOnly {
				_ = unlockFile(guard)
				_ = guard.Close()
				fmt.Println("busy")
				os.Exit(0)
			}
			_ = unlockFile(guard)
			_ = guard.Close()
			time.Sleep(25 * time.Millisecond)
			goto retry
		}
		if alive {
			_ = unlockFile(guard)
			_ = guard.Close()
			if *tryOnly {
				fmt.Println("busy")
				os.Exit(0)
			}
			time.Sleep(25 * time.Millisecond)
			goto retry
		}
		if err := os.Remove(*path); err != nil && !os.IsNotExist(err) {
			_ = unlockFile(guard)
			_ = guard.Close()
			fmt.Fprintf(os.Stderr, "remove stale metadata: %v\n", err)
			os.Exit(1)
		}
	} else if readErr != nil && !os.IsNotExist(readErr) {
		_ = unlockFile(guard)
		_ = guard.Close()
		fmt.Fprintf(os.Stderr, "build lock metadata requires manual recovery: %s: %v\n", *path, readErr)
		os.Exit(1)
	}
	defer guard.Close()
	defer unlockFile(guard)
	if err := publishOwner(*path, data, true); err != nil {
		fmt.Fprintf(os.Stderr, "publish metadata: %v\n", err)
		os.Exit(1)
	}
	if !*runCommand {
		fmt.Println("locked")
	}
	exitCode := 0
	if *runCommand {
		args := flag.Args()
		if len(args) == 0 {
			fmt.Fprintln(os.Stderr, "--run requires a command")
			exitCode = 2
		} else {
			cmd := exec.Command(args[0], args[1:]...)
			cmd.Stdout, cmd.Stderr, cmd.Stdin = os.Stdout, os.Stderr, os.Stdin
			cmd.Env = append(os.Environ(), "BRERA_BUILD_LOCK_HELD=1", "BRERA_BUILD_LOCK_TOKEN="+*token, "BRERA_BUILD_LOCK_PATH="+*path)
			configureSupervisedCommand(cmd)
			signals := make(chan os.Signal, 2)
			signal.Notify(signals, os.Interrupt, syscall.SIGTERM)
			defer signal.Stop(signals)
			go func() {
				for sig := range signals {
					forwardSupervisedSignal(cmd, sig)
				}
			}()
			if err := runSupervisedCommand(cmd, func(pid int) error {
				entry.CommandPID = pid
				entry.CommandStartTime = processStartTime(pid)
				updated, marshalErr := json.Marshal(entry)
				if marshalErr != nil {
					return marshalErr
				}
				return publishOwner(*path, updated, false)
			}); err != nil {
				if code, ok := commandExitCode(err); ok {
					exitCode = code
				} else {
					fmt.Fprintf(os.Stderr, "run locked command: %v\n", err)
					exitCode = 1
				}
			}
		}
	} else {
		_, _ = io.Copy(io.Discard, os.Stdin)
	}
	if current, readErr := os.ReadFile(*path); readErr == nil {
		var currentOwner owner
		if json.Unmarshal(current, &currentOwner) == nil && currentOwner.Token == *token {
			_ = os.Remove(*path)
		}
	}
	if exitCode != 0 {
		os.Exit(exitCode)
	}
}
