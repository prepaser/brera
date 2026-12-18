package safelog

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestReportWritesCacheAndPresents(t *testing.T) {
	cache := t.TempDir()
	var presented string
	var stderr strings.Builder
	report("brera", "brera.log", "brera", errors.New("failed"), reportOps{
		cacheDir: func() (string, error) { return cache, nil },
		mkdirAll: os.MkdirAll,
		open:     Open,
		present:  func(message string) { presented = message },
		stderr:   &stderr,
		now:      func() time.Time { return time.Date(2026, 8, 28, 1, 2, 3, 0, time.UTC) },
	})

	const want = "2026-08-28T01:02:03Z brera: failed\n"
	if presented != want {
		t.Fatalf("presented = %q, want %q", presented, want)
	}
	if got := stderr.String(); got != want {
		t.Fatalf("stderr = %q, want %q", got, want)
	}
	data, err := os.ReadFile(filepath.Join(cache, "brera", "brera.log"))
	if err != nil {
		t.Fatal(err)
	}
	if got := string(data); got != want {
		t.Fatalf("log = %q, want %q", got, want)
	}
}

func TestReportPresentsWhenCacheUnavailable(t *testing.T) {
	var presented string
	var stderr strings.Builder
	report("brera", "brera.log", "brera", errors.New("failed"), reportOps{
		cacheDir: func() (string, error) { return "", errors.New("no cache") },
		present:  func(message string) { presented = message },
		stderr:   &stderr,
		now:      func() time.Time { return time.Unix(0, 0).UTC() },
	})
	if presented == "" || stderr.String() != presented {
		t.Fatalf("presentation = %q, stderr = %q", presented, stderr.String())
	}
}
