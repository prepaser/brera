package main

import (
	"fmt"
	"os"
	"os/exec"
)

func buildRuntime(minify bool, lockToken string) error {
	cmd := exec.Command("npm", "run", "build:core")
	cmd.Stdout = os.Stdout
	cmd.Stderr = os.Stderr
	cmd.Env = setEnv(os.Environ(), "BRERA_RUNTIME_BUILD_LOCK_HELD", "1")
	cmd.Env = setEnv(cmd.Env, "BRERA_RUNTIME_BUILD_LOCK_TOKEN", lockToken)
	release := "0"
	if minify {
		release = "1"
	}
	cmd.Env = setEnv(cmd.Env, "BRERA_RELEASE", release)
	if err := cmd.Run(); err != nil {
		return fmt.Errorf("npm run build:core: %w", err)
	}
	return nil
}

func recoverRuntimeBuild(lockToken string) error {
	cmd := exec.Command("node", "tools/build-runtime.mjs", "--recover-only")
	cmd.Stdout = os.Stdout
	cmd.Stderr = os.Stderr
	cmd.Env = setEnv(os.Environ(), "BRERA_RUNTIME_BUILD_LOCK_HELD", "1")
	cmd.Env = setEnv(cmd.Env, "BRERA_RUNTIME_BUILD_LOCK_TOKEN", lockToken)
	if err := cmd.Run(); err != nil {
		return fmt.Errorf("recover runtime build: %w", err)
	}
	return nil
}
