//go:build brera_player

package main

import (
	"context"
	_ "embed"
	"fmt"
	"os"
	"path/filepath"
	"runtime"

	"brera/internal/desktop"
	"brera/internal/launcher/safelog"
)

//go:embed brera-player.html
var playerHTML []byte

func init() {
	runtime.LockOSThread()
}

func main() {
	restartContext, err := desktop.ConsumeRestartContext()
	if err != nil {
		reportError(err)
		os.Exit(1)
	}
	exe, err := os.Executable()
	if err != nil {
		reportError(fmt.Errorf("locate executable: %w", err))
		os.Exit(1)
	}

	root := filepath.Dir(exe)
	if err := desktop.Run(context.Background(), desktop.Config{
		Title:          "Brera Player",
		Root:           root,
		HTML:           playerHTML,
		RestartContext: restartContext,
		Reserved:       []string{filepath.Base(exe), "brera-player.log"},
		Debug:          os.Getenv("BRERA_WEBVIEW_DEBUG") == "1",
	}); err != nil {
		reportError(err)
		os.Exit(1)
	}
}

func reportError(err error) {
	safelog.Report("brera", "brera-player.log", "brera-player", err)
}
