//go:build unix

package launcher

import (
	"context"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"syscall"
	"testing"
	"time"
)

func TestFIFOIsRejectedWithoutOpeningIt(t *testing.T) {
	const rootEnv = "BRERA_TEST_FIFO_ROOT"
	if root := os.Getenv(rootEnv); root != "" {
		s := startTestServer(t, root, Config{})
		url := s.URL()[:strings.LastIndex(s.URL(), "/")+1] + "pipe"
		resp, err := (&http.Client{Timeout: 3 * time.Second}).Get(url)
		if err != nil {
			t.Fatal(err)
		}
		status(t, resp, http.StatusForbidden)
		return
	}
	root := t.TempDir()
	if err := syscall.Mkfifo(filepath.Join(root, "pipe"), 0o600); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 12*time.Second)
	defer cancel()
	cmd := exec.CommandContext(ctx, os.Args[0], "-test.run=^TestFIFOIsRejectedWithoutOpeningIt$", "-test.timeout=10s")
	cmd.Env = append(os.Environ(), rootEnv+"="+root)
	output, err := cmd.CombinedOutput()
	if ctx.Err() != nil {
		t.Fatalf("FIFO check did not terminate: %v\n%s", ctx.Err(), output)
	}
	if err != nil {
		t.Fatalf("FIFO check failed: %v\n%s", err, output)
	}
}
