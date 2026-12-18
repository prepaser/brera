package safelog

import (
	"fmt"
	"io"
	"os"
	"path/filepath"
	"time"
)

type reportOps struct {
	cacheDir func() (string, error)
	mkdirAll func(string, os.FileMode) error
	open     func(string, string) (*os.File, error)
	present  func(string)
	stderr   io.Writer
	now      func() time.Time
}

// Report persists a startup error in the user cache and presents it to the user.
// It deliberately does not require the executable's directory: startup can fail
// before that directory is known.
func Report(cacheName, fileName, prefix string, err error) {
	report(cacheName, fileName, prefix, err, reportOps{
		cacheDir: os.UserCacheDir,
		mkdirAll: os.MkdirAll,
		open:     Open,
		present:  showError,
		stderr:   os.Stderr,
		now:      time.Now,
	})
}

func report(cacheName, fileName, prefix string, err error, ops reportOps) {
	message := fmt.Sprintf("%s %s: %v\n", ops.now().Format(time.RFC3339), prefix, err)
	if cache, cacheErr := ops.cacheDir(); cacheErr == nil {
		root := filepath.Join(cache, cacheName)
		if ops.mkdirAll(root, 0o700) == nil {
			if file, fileErr := ops.open(root, fileName); fileErr == nil {
				_, _ = file.WriteString(message)
				_ = file.Close()
			}
		}
	}
	ops.present(message)
	_, _ = fmt.Fprint(ops.stderr, message)
}
