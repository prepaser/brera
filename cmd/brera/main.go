//go:build brera_app

package main

import (
	"context"
	_ "embed"
	"os"
	"runtime"

	"brera/internal/desktop"
	"brera/internal/launcher/safelog"
)

//go:embed brera.html
var appHTML []byte

func init() {
	runtime.LockOSThread()
}

func main() {
	restartContext, err := desktop.ConsumeRestartContext()
	if err != nil {
		reportAppError(err)
		os.Exit(1)
	}
	if err := desktop.Run(context.Background(), desktop.Config{
		Title:          "Brera",
		HTML:           appHTML,
		RestartContext: restartContext,
		Debug:          os.Getenv("BRERA_WEBVIEW_DEBUG") == "1",
	}); err != nil {
		reportAppError(err)
		os.Exit(1)
	}
}

func reportAppError(err error) {
	safelog.Report("brera", "brera.log", "brera", err)
}
