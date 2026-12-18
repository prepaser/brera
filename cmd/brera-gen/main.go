package main

import (
	"bytes"
	"flag"
	"fmt"
	"html/template"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"time"
)

type pageData struct {
	Version           string
	LicenseID         string
	LicenseText       string
	FontLicense       string
	ThirdPartyNotices string
	BuildTime         string
	CSS               template.CSS
	JS                template.JS
	WASM              template.HTML
}

func main() {
	src := flag.String("src", "runtime", "runtime asset directory")
	out := flag.String("out", "brera.html", "output HTML path")
	buildTime := flag.String("build-time", "dev", "build metadata string")
	minify := flag.Bool("minify", false, "minify embedded JavaScript and CSS")
	launcher := flag.Bool("launcher", false, "generate the launcher-embedded runtime")
	flag.Parse()
	held := os.Getenv("BRERA_BUILD_LOCK_HELD") == "1"
	if !held {
		if err := runUnderBuildSupervisor(os.Args[1:]); err != nil {
			fmt.Fprintf(os.Stderr, "brera-gen: %v\n", err)
			os.Exit(1)
		}
		return
	}
	lockToken := os.Getenv("BRERA_BUILD_LOCK_TOKEN")
	lockPath := os.Getenv("BRERA_BUILD_LOCK_PATH")
	if sameRuntimeBuildLockPath(lockPath) {
		if !ownsRuntimeBuildLock(lockToken) {
			fmt.Fprintln(os.Stderr, "brera-gen: runtime build lock ownership lost")
			os.Exit(1)
		}
	} else {
		if lockPath == "" || !ownsBuildLockAt(lockPath, lockToken) {
			fmt.Fprintln(os.Stderr, "brera-gen: inherited build lock ownership lost")
			os.Exit(1)
		}
		if err := runUnderBuildSupervisor(os.Args[1:]); err != nil {
			fmt.Fprintf(os.Stderr, "brera-gen: %v\n", err)
			os.Exit(1)
		}
		return
	}

	if err := run(*src, *out, *buildTime, *minify, *launcher, lockToken); err != nil {
		fmt.Fprintf(os.Stderr, "brera-gen: %v\n", err)
		os.Exit(1)
	}
}

func sameRuntimeBuildLockPath(path string) bool {
	if path == "" {
		return false
	}
	actual := canonicalPath(path)
	runtimePath := canonicalPath(filepath.Join("build", "runtime", ".build-lock"))
	if runtime.GOOS == "windows" {
		if strings.EqualFold(actual, runtimePath) {
			return true
		}
	} else if actual == runtimePath {
		return true
	}
	entry, err := os.Stat(path)
	if err != nil {
		return false
	}
	runtimeEntry, err := os.Stat(filepath.Join("build", "runtime", ".build-lock"))
	if err != nil {
		return false
	}
	return os.SameFile(entry, runtimeEntry)
}

func canonicalPath(path string) string {
	absolute, err := filepath.Abs(path)
	if err != nil {
		return ""
	}
	current := absolute
	suffix := make([]string, 0, 2)
	for {
		actual, err := filepath.EvalSymlinks(current)
		if err == nil {
			for _, s := range slices.Backward(suffix) {
				actual = filepath.Join(actual, s)
			}
			return filepath.Clean(actual)
		}
		parent := filepath.Dir(current)
		if parent == current {
			return filepath.Clean(absolute)
		}
		suffix = append(suffix, filepath.Base(current))
		current = parent
	}
}

func runUnderBuildSupervisor(args []string) error {
	lockPath := filepath.Join("build", "runtime", ".build-lock")
	if err := os.MkdirAll(filepath.Dir(lockPath), 0o755); err != nil {
		return err
	}
	cacheDir, err := filepath.Abs(filepath.Join("build", ".cache", "go"))
	if err != nil {
		return err
	}
	tempDir, err := filepath.Abs(filepath.Join("build", ".tmp", "go"))
	if err != nil {
		return err
	}
	if err := os.MkdirAll(cacheDir, 0o755); err != nil {
		return err
	}
	if err := os.MkdirAll(tempDir, 0o755); err != nil {
		return err
	}
	token := fmt.Sprintf("generator-%d", time.Now().UnixNano())
	commandArgs := []string{"run", "./tools/build-lock", "--lock", lockPath, "--token", token, "--owner-pid", fmt.Sprint(os.Getpid()), "--run", "--", "go", "run", "./cmd/brera-gen"}
	commandArgs = append(commandArgs, args...)
	cmd := exec.Command("go", commandArgs...)
	cmd.Stdout, cmd.Stderr = os.Stdout, os.Stderr
	cmd.Env = setEnv(os.Environ(), "BRERA_BUILD_LOCK_HELD", "1")
	cmd.Env = setEnv(cmd.Env, "BRERA_BUILD_LOCK_TOKEN", token)
	cmd.Env = setEnv(cmd.Env, "BRERA_BUILD_LOCK_PATH", lockPath)
	if os.Getenv("GOCACHE") == "" {
		cmd.Env = setEnv(cmd.Env, "GOCACHE", cacheDir)
	}
	if os.Getenv("GOTMPDIR") == "" {
		cmd.Env = setEnv(cmd.Env, "GOTMPDIR", tempDir)
	}
	if err := cmd.Run(); err != nil {
		return err
	}
	return nil
}

func run(src, out, buildTime string, minify, launcher bool, inheritedRuntimeToken string) error {
	page, err := loadAboutMetadata()
	if err != nil {
		return err
	}
	if err := rejectGeneratedOutputAlias(src, out); err != nil {
		return err
	}
	lockToken := inheritedRuntimeToken
	if !ownsRuntimeBuildLock(lockToken) {
		return fmt.Errorf("runtime build lock ownership lost")
	}
	if os.Getenv("BRERA_SKIP_BUILD") != "1" {
		if err := buildRuntime(minify, lockToken); err != nil {
			return err
		}
	} else if err := recoverRuntimeBuild(lockToken); err != nil {
		return err
	}
	jsBytes, err := loadRuntimeBundle(filepath.Join("build", "runtime"))
	if err != nil {
		return err
	}
	wasmBase64, err := loadRuntimeWasmBase64(filepath.Join("build", "runtime"))
	if err != nil {
		return err
	}

	htmlBytes, cssBytes, err := loadPageAssets(src)
	if err != nil {
		return err
	}

	jsBytes, cssBytes, err = optimizeAssets(jsBytes, cssBytes, minify)
	if err != nil {
		return err
	}
	cssBytes = escapeStyleEndTags(cssBytes)
	if launcher {
		jsBytes = enableLauncherMode(jsBytes)
	}
	jsBytes = escapeScriptEndTags(jsBytes)

	tmpl, err := template.New("runtime").Parse(string(htmlBytes))
	if err != nil {
		return fmt.Errorf("parse template: %w", err)
	}

	var buf bytes.Buffer
	page.BuildTime = buildTime
	page.CSS = template.CSS(strings.TrimSpace(string(cssBytes)))
	page.JS = template.JS(strings.TrimSpace(string(jsBytes)))
	page.WASM = template.HTML(wasmBase64)
	err = tmpl.Execute(&buf, page)
	if err != nil {
		return fmt.Errorf("render template: %w", err)
	}
	if err := validateRuntimeTemplate(buf.Bytes(), wasmBase64, string(page.JS)); err != nil {
		return err
	}

	outDir := filepath.Dir(out)
	if outDir != "." {
		if err := os.MkdirAll(outDir, 0o755); err != nil {
			return fmt.Errorf("create output directory: %w", err)
		}
	}

	if !ownsRuntimeBuildLock(lockToken) {
		return fmt.Errorf("runtime build lock ownership lost")
	}
	if err := writeOutputAtomically(out, buf.Bytes(), replaceGeneratedOutput); err != nil {
		return fmt.Errorf("write %s: %w", out, err)
	}

	return nil
}
