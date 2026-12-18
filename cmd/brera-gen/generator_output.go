package main

import (
	"crypto/sha256"
	"fmt"
	"io"
	"os"
	"path/filepath"
	"runtime"
	"slices"
	"strconv"
	"strings"
)

func rejectGeneratedOutputAlias(src, out string) error {
	protectedFiles := []string{
		"Cargo.toml",
		"LICENSE",
		filepath.Join("runtime", "THIRD_PARTY_NOTICES"),
		filepath.Join("runtime", "fonts", "OFL-1.1.txt"),
		filepath.Join(src, "index.html"),
		filepath.Join(src, "style.css"),
		filepath.Join(src, "fonts", "brera-era-mono.woff2"),
	}
	runtimeDir := filepath.Join("build", "runtime")
	for _, name := range []string{
		"worker.js",
		"ui.js",
		"brera_wasm.opt.wasm",
		"wasm-opt-cache.json",
		".build-lock",
		".build-lock.guard",
		".runtime-publish-transaction.json",
	} {
		protectedFiles = append(protectedFiles, filepath.Join(runtimeDir, name))
	}
	cargoTargetDir := os.Getenv("CARGO_TARGET_DIR")
	if cargoTargetDir == "" {
		cargoTargetDir = "target"
	}
	protectedFiles = append(protectedFiles, filepath.Join(cargoTargetDir, "wasm32-unknown-unknown", "release", "brera_wasm.wasm"))
	protectedTrees := []string{filepath.Join(runtimeDir, "wasm")}
	canonicalOutput, err := canonicalGeneratedPath(out)
	if err != nil {
		return fmt.Errorf("canonicalize output path: %w", err)
	}
	for _, protected := range protectedFiles {
		canonicalPath, err := canonicalGeneratedPath(protected)
		if err != nil {
			return fmt.Errorf("canonicalize protected path %s: %w", protected, err)
		}
		if canonicalOutput == canonicalPath {
			return fmt.Errorf("output path aliases protected generator input: %s", protected)
		}
	}
	for _, protected := range protectedTrees {
		canonicalPath, err := canonicalGeneratedPath(protected)
		if err != nil {
			return fmt.Errorf("canonicalize protected path %s: %w", protected, err)
		}
		relative, err := filepath.Rel(canonicalPath, canonicalOutput)
		if err == nil && (relative == "." || relative != ".." && !strings.HasPrefix(relative, ".."+string(filepath.Separator))) {
			return fmt.Errorf("output path aliases protected generator input: %s", protected)
		}
	}
	return nil
}

func canonicalGeneratedPath(path string) (string, error) {
	absolute, err := filepath.Abs(path)
	if err != nil {
		return "", err
	}
	current := filepath.Clean(absolute)
	var suffix []string
	for {
		resolved, err := filepath.EvalSymlinks(current)
		if err == nil {
			absolute, err = filepath.Abs(resolved)
			if err != nil {
				return "", err
			}
			for _, s := range slices.Backward(suffix) {
				absolute = filepath.Join(absolute, s)
			}
			if runtime.GOOS == "windows" {
				return strings.ToLower(absolute), nil
			}
			return absolute, nil
		}
		if !os.IsNotExist(err) {
			return "", err
		}
		parent := filepath.Dir(current)
		if parent == current {
			return "", err
		}
		suffix = append(suffix, filepath.Base(current))
		current = parent
	}
}

func writeOutputAtomically(path string, data []byte, replace func(string, string) error) error {
	directory := filepath.Dir(path)
	prefix, err := generatedOutputTempPrefix(path)
	if err != nil {
		return err
	}
	if err := cleanupGeneratedOutputTemps(directory, prefix); err != nil {
		return err
	}
	file, err := os.CreateTemp(directory, fmt.Sprintf("%s%d-%s-", prefix, os.Getpid(), generatedOutputProcessIdentity(os.Getpid())))
	if err != nil {
		return err
	}
	temporary := file.Name()
	committed := false
	defer func() {
		if !committed {
			_ = os.Remove(temporary)
		}
	}()
	if err := file.Chmod(0o644); err != nil {
		_ = file.Close()
		return err
	}
	if written, err := file.Write(data); err != nil || written != len(data) {
		_ = file.Close()
		if err != nil {
			return err
		}
		return io.ErrShortWrite
	}
	if err := file.Sync(); err != nil {
		_ = file.Close()
		return err
	}
	if err := file.Close(); err != nil {
		return err
	}
	if err := replace(temporary, path); err != nil {
		return err
	}
	committed = true
	return syncGeneratedOutputDirectory(directory)
}

func generatedOutputTempPrefix(path string) (string, error) {
	absolute, err := filepath.Abs(path)
	if err != nil {
		return "", err
	}
	digest := sha256.Sum256([]byte(filepath.Clean(absolute)))
	return fmt.Sprintf(".brera-output-%x-", digest[:8]), nil
}

func generatedOutputProcessIdentity(pid int) string {
	identity := runtimeProcessStartTime(pid)
	if identity == "" {
		return "unknown"
	}
	digest := sha256.Sum256([]byte(identity))
	return fmt.Sprintf("%x", digest[:8])
}

func cleanupGeneratedOutputTemps(directory, prefix string) error {
	entries, err := os.ReadDir(directory)
	if err != nil {
		return err
	}
	for _, entry := range entries {
		if !strings.HasPrefix(entry.Name(), prefix) {
			continue
		}
		parts := strings.SplitN(strings.TrimPrefix(entry.Name(), prefix), "-", 3)
		if len(parts) != 3 || parts[1] == "" {
			continue
		}
		pid, err := strconv.Atoi(parts[0])
		if err != nil || pid <= 0 {
			continue
		}
		info, err := entry.Info()
		if err != nil {
			return err
		}
		if !info.Mode().IsRegular() {
			continue
		}
		if runtimeProcessAlive(pid) {
			identity := generatedOutputProcessIdentity(pid)
			if parts[1] == "unknown" || identity == "unknown" || parts[1] == identity {
				continue
			}
		}
		if err := os.Remove(filepath.Join(directory, entry.Name())); err != nil && !os.IsNotExist(err) {
			return err
		}
	}
	return nil
}

func enableLauncherMode(js []byte) []byte {
	const prelude = "globalThis.__BRERA_LAUNCHER__=true;\n"
	out := make([]byte, 0, len(prelude)+len(js))
	out = append(out, prelude...)
	return append(out, js...)
}
