//go:build unix

package launcher

import (
	"context"
	"errors"
	"os"
	"time"

	"golang.org/x/sys/unix"
)

func lockMutation(ctx context.Context, root *os.Root) (func(), error) {
	global, err := os.Open("/")
	if err != nil {
		return nil, err
	}
	if err := lockMutationFile(ctx, global); err != nil {
		_ = global.Close()
		return nil, err
	}
	directory, err := root.Open(".")
	if err != nil {
		_ = unix.Flock(int(global.Fd()), unix.LOCK_UN)
		_ = global.Close()
		return nil, err
	}
	globalInfo, globalErr := global.Stat()
	rootInfo, rootErr := directory.Stat()
	if err := errors.Join(globalErr, rootErr); err != nil {
		_ = directory.Close()
		_ = unix.Flock(int(global.Fd()), unix.LOCK_UN)
		_ = global.Close()
		return nil, err
	}
	if os.SameFile(globalInfo, rootInfo) {
		_ = directory.Close()
		return func() { _ = unix.Flock(int(global.Fd()), unix.LOCK_UN); _ = global.Close() }, nil
	}
	if err := lockMutationFile(ctx, directory); err != nil {
		_ = directory.Close()
		_ = unix.Flock(int(global.Fd()), unix.LOCK_UN)
		_ = global.Close()
		return nil, err
	}
	return func() {
		_ = unix.Flock(int(directory.Fd()), unix.LOCK_UN)
		_ = directory.Close()
		_ = unix.Flock(int(global.Fd()), unix.LOCK_UN)
		_ = global.Close()
	}, nil
}

func lockMutationFile(ctx context.Context, file *os.File) error {
	for {
		if err := ctx.Err(); err != nil {
			return err
		}
		err := unix.Flock(int(file.Fd()), unix.LOCK_EX|unix.LOCK_NB)
		if err == nil {
			return nil
		}
		if errors.Is(err, unix.EINTR) {
			continue
		}
		if !errors.Is(err, unix.EWOULDBLOCK) && !errors.Is(err, unix.EAGAIN) {
			return err
		}
		timer := time.NewTimer(10 * time.Millisecond)
		select {
		case <-ctx.Done():
			timer.Stop()
			return ctx.Err()
		case <-timer.C:
		}
	}
}
