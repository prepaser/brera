//go:build !unix && !windows

package launcher

import (
	"context"
	"errors"
	"os"
)

func lockMutation(context.Context, *os.Root) (func(), error) {
	return nil, errors.New("cross-process mutation locking is unavailable")
}
