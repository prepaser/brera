package desktop

import "testing"

func TestShouldDisableWebKitDMABufRenderer(t *testing.T) {
	tests := []struct {
		name         string
		goos         string
		nvidiaModule bool
		env          map[string]string
		want         bool
	}{
		{name: "linux nvidia x11", goos: "linux", nvidiaModule: true, env: map[string]string{"XDG_SESSION_TYPE": "x11", "DISPLAY": ":0"}, want: true},
		{name: "display fallback", goos: "linux", nvidiaModule: true, env: map[string]string{"DISPLAY": ":0"}, want: true},
		{name: "explicit gdk x11", goos: "linux", nvidiaModule: true, env: map[string]string{"GDK_BACKEND": "x11"}, want: true},
		{name: "wayland fallback to x11", goos: "linux", nvidiaModule: true, env: map[string]string{"GDK_BACKEND": "wayland,x11", "DISPLAY": ":0"}, want: true},
		{name: "wayland socket first", goos: "linux", nvidiaModule: true, env: map[string]string{"GDK_BACKEND": "wayland,x11", "DISPLAY": ":0", "WAYLAND_SOCKET": "3"}, want: false},
		{name: "wayland first and available", goos: "linux", nvidiaModule: true, env: map[string]string{"GDK_BACKEND": "wayland,x11", "DISPLAY": ":0", "WAYLAND_DISPLAY": "wayland-0"}, want: false},
		{name: "x11 first and both available", goos: "linux", nvidiaModule: true, env: map[string]string{"GDK_BACKEND": "x11,wayland", "DISPLAY": ":0", "WAYLAND_DISPLAY": "wayland-0"}, want: true},
		{name: "explicit gdk wayland", goos: "linux", nvidiaModule: true, env: map[string]string{"GDK_BACKEND": "wayland", "DISPLAY": ":0"}, want: false},
		{name: "mixed gdk backends", goos: "linux", nvidiaModule: true, env: map[string]string{"GDK_BACKEND": "x11,wayland", "DISPLAY": ":0"}, want: true},
		{name: "wildcard gdk fallback", goos: "linux", nvidiaModule: true, env: map[string]string{"GDK_BACKEND": "x11,*", "DISPLAY": ":0"}, want: true},
		{name: "wayland session", goos: "linux", nvidiaModule: true, env: map[string]string{"XDG_SESSION_TYPE": "wayland", "DISPLAY": ":0"}, want: false},
		{name: "wayland display fallback", goos: "linux", nvidiaModule: true, env: map[string]string{"WAYLAND_DISPLAY": "wayland-0", "DISPLAY": ":0"}, want: false},
		{name: "no display", goos: "linux", nvidiaModule: true, env: map[string]string{"XDG_SESSION_TYPE": "x11"}, want: false},
		{name: "no nvidia module", goos: "linux", env: map[string]string{"DISPLAY": ":0"}, want: false},
		{name: "non-linux", goos: "darwin", nvidiaModule: true, env: map[string]string{"DISPLAY": ":0"}, want: false},
	}

	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			lookupEnv := func(key string) (string, bool) {
				value, ok := tt.env[key]
				return value, ok
			}
			if got := shouldDisableWebKitDMABufRenderer(tt.goos, tt.nvidiaModule, lookupEnv); got != tt.want {
				t.Fatalf("shouldDisableWebKitDMABufRenderer() = %v, want %v", got, tt.want)
			}
		})
	}
}

func TestConfigureWebKitEnvironmentRespectsExplicitValue(t *testing.T) {
	for _, tt := range []struct {
		name  string
		value string
	}{
		{name: "empty", value: ""},
		{name: "zero", value: "0"},
	} {
		t.Run(tt.name, func(t *testing.T) {
			env := map[string]string{webkitDisableDMABufRenderer: tt.value}
			set := false
			configureWebKitEnvironmentWith("linux", true, func(key string) (string, bool) {
				value, ok := env[key]
				return value, ok
			}, func(key, value string) error {
				set = true
				return nil
			})
			if set {
				t.Fatal("overwrote explicit WEBKIT_DISABLE_DMABUF_RENDERER")
			}
		})
	}
}

func TestConfigureWebKitEnvironmentSetsNvidiaX11Default(t *testing.T) {
	env := map[string]string{"XDG_SESSION_TYPE": "x11", "DISPLAY": ":0"}
	var setKey, setValue string
	configureWebKitEnvironmentWith("linux", true, func(key string) (string, bool) {
		value, ok := env[key]
		return value, ok
	}, func(key, value string) error {
		setKey, setValue = key, value
		return nil
	})
	if setKey != webkitDisableDMABufRenderer || setValue != "1" {
		t.Fatalf("setenv(%q, %q), want (%q, %q)", setKey, setValue, webkitDisableDMABufRenderer, "1")
	}
}
