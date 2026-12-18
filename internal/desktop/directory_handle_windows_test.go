//go:build windows

package desktop

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestTrackedDirectoryAllowsRename(t *testing.T) {
	for _, long := range []bool{false, true} {
		t.Run(map[bool]string{false: "short", true: "long"}[long], func(t *testing.T) {
			parent := t.TempDir()
			if long {
				for len(parent) < 280 {
					parent = filepath.Join(parent, strings.Repeat("d", 20))
				}
				if err := os.MkdirAll(parent, 0700); err != nil {
					t.Fatal(err)
				}
			}
			path := filepath.Join(parent, "project")
			if err := os.Mkdir(path, 0700); err != nil {
				t.Fatal(err)
			}
			file, err := openTrackedDirectory(path)
			if err != nil {
				t.Fatal(err)
			}
			defer file.Close()
			moved := filepath.Join(parent, "moved")
			if err := os.Rename(path, moved); err != nil {
				t.Fatal(err)
			}
			before, err := file.Stat()
			if err != nil {
				t.Fatal(err)
			}
			after, err := os.Stat(moved)
			if err != nil {
				t.Fatal(err)
			}
			if !os.SameFile(before, after) {
				t.Fatal("tracked directory changed after rename")
			}
		})
	}
}
