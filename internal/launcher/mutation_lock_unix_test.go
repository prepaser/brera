//go:build unix

package launcher

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"testing"
	"time"

	"golang.org/x/sys/unix"
)

func TestMutationCoordinatorCoversDifferentRoots(t *testing.T) {
	parent := t.TempDir()
	child := filepath.Join(parent, "child")
	if err := os.Mkdir(child, 0o700); err != nil {
		t.Fatal(err)
	}
	for _, test := range []struct{ name, root string }{{"parent", parent}, {"child", child}, {"filesystem-root", "/"}} {
		t.Run(test.name, func(t *testing.T) {
			root, err := os.OpenRoot(test.root)
			if err != nil {
				t.Fatal(err)
			}
			defer root.Close()
			ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
			defer cancel()
			release, err := lockMutation(ctx, root)
			if err != nil {
				t.Fatal(err)
			}
			defer release()
			other, err := os.Open("/")
			if err != nil {
				t.Fatal(err)
			}
			defer other.Close()
			err = unix.Flock(int(other.Fd()), unix.LOCK_EX|unix.LOCK_NB)
			if err == nil {
				_ = unix.Flock(int(other.Fd()), unix.LOCK_UN)
				t.Fatal("another descriptor acquired the global coordinator")
			}
			if !errors.Is(err, unix.EWOULDBLOCK) && !errors.Is(err, unix.EAGAIN) {
				t.Fatalf("global coordinator: %v", err)
			}
		})
	}
}
