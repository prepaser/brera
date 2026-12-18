package desktop

import (
	"os"
	"runtime"
	"strings"

	"github.com/crgimenes/glaze"
)

const webkitDisableDMABufRenderer = "WEBKIT_DISABLE_DMABUF_RENDERER"

func newWebView(debug bool) (webView, error) {
	configureWebKitEnvironment()
	return glaze.New(debug)
}

func configureWebKitEnvironment() {
	if runtime.GOOS != "linux" {
		return
	}
	configureWebKitEnvironmentWith(runtime.GOOS, nvidiaModuleLoaded(), os.LookupEnv, os.Setenv)
}

func configureWebKitEnvironmentWith(
	goos string,
	nvidiaModule bool,
	lookupEnv func(string) (string, bool),
	setenv func(string, string) error,
) {
	if _, ok := lookupEnv(webkitDisableDMABufRenderer); ok {
		return
	}
	if !shouldDisableWebKitDMABufRenderer(goos, nvidiaModule, lookupEnv) {
		return
	}
	_ = setenv(webkitDisableDMABufRenderer, "1")
}

func nvidiaModuleLoaded() bool {
	_, err := os.Stat("/sys/module/nvidia")
	return err == nil
}

func shouldDisableWebKitDMABufRenderer(goos string, nvidiaModule bool, lookupEnv func(string) (string, bool)) bool {
	if goos != "linux" || !nvidiaModule {
		return false
	}
	if backend, ok := lookupEnv("GDK_BACKEND"); ok && strings.TrimSpace(backend) != "" {
		for choice := range strings.SplitSeq(backend, ",") {
			switch strings.ToLower(strings.TrimSpace(choice)) {
			case "x11":
				if nonEmptyEnv(lookupEnv, "DISPLAY") || !hasBackend(backend, "wayland") && !hasBackend(backend, "*") {
					return true
				}
			case "wayland":
				if nonEmptyEnv(lookupEnv, "WAYLAND_DISPLAY") || nonEmptyEnv(lookupEnv, "WAYLAND_SOCKET") {
					return false
				}
			case "*":
				return x11Session(lookupEnv)
			}
		}
		return false
	}
	return x11Session(lookupEnv)
}

func x11Session(lookupEnv func(string) (string, bool)) bool {
	if session, ok := lookupEnv("XDG_SESSION_TYPE"); ok {
		switch strings.ToLower(strings.TrimSpace(session)) {
		case "wayland":
			return false
		case "x11":
			return nonEmptyEnv(lookupEnv, "DISPLAY")
		}
	}
	if nonEmptyEnv(lookupEnv, "WAYLAND_DISPLAY") || nonEmptyEnv(lookupEnv, "WAYLAND_SOCKET") {
		return false
	}
	return nonEmptyEnv(lookupEnv, "DISPLAY")
}

func hasBackend(value, want string) bool {
	for backend := range strings.SplitSeq(value, ",") {
		if strings.EqualFold(strings.TrimSpace(backend), want) {
			return true
		}
	}
	return false
}

func nonEmptyEnv(lookupEnv func(string) (string, bool), key string) bool {
	value, ok := lookupEnv(key)
	return ok && strings.TrimSpace(value) != ""
}
