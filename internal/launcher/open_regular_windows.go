//go:build windows

package launcher

import "os"

func openRegularCandidate(root *os.Root, path string) (*os.File, error) {
	return root.Open(path)
}
