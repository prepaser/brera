//go:build windows

package launcher

import (
	"context"
	"os"
	"path/filepath"
	"runtime"
	"testing"
	"time"

	"golang.org/x/sys/windows"
)

func TestMutationCoordinatorCoversDifferentRoots(t *testing.T) {
	parent := t.TempDir()
	child := filepath.Join(parent, "child")
	if err := os.Mkdir(child, 0o700); err != nil {
		t.Fatal(err)
	}
	for _, test := range []struct{ name, root string }{{"parent", parent}, {"child", child}} {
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
			type result struct {
				status uint32
				err    error
			}
			done := make(chan result, 1)
			go func() {
				runtime.LockOSThread()
				defer runtime.UnlockOSThread()
				name, err := windows.UTF16PtrFromString(`Global\Brera.Launcher.Mutations`)
				if err != nil {
					done <- result{err: err}
					return
				}
				mutex, err := windows.OpenMutex(windows.SYNCHRONIZE|windows.MUTEX_MODIFY_STATE, false, name)
				if err != nil {
					done <- result{err: err}
					return
				}
				defer windows.CloseHandle(mutex)
				status, err := windows.WaitForSingleObject(mutex, 0)
				if status == windows.WAIT_OBJECT_0 || status == windows.WAIT_ABANDONED {
					_ = windows.ReleaseMutex(mutex)
				}
				done <- result{status: status, err: err}
			}()
			select {
			case result := <-done:
				if result.err != nil || result.status != uint32(windows.WAIT_TIMEOUT) {
					t.Fatalf("global coordinator status %d, %v", result.status, result.err)
				}
			case <-ctx.Done():
				t.Fatal(ctx.Err())
			}
		})
	}
}
