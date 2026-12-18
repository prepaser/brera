//go:build !unix

package safelog

import "os"

func openExisting(root *os.Root, name string) (*os.File, error) {
	return root.OpenFile(name, os.O_RDWR|os.O_APPEND, 0)
}
