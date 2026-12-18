//go:build !linux

package launcher

import (
	"io/fs"
	"os"
)

const cachePrivateAliases = false

type privateAliasWitness struct{}

func newPrivateAliasWitness() *privateAliasWitness { return nil }
func (*privateAliasWitness) add(_ *os.File) bool   { return false }
func (*privateAliasWitness) valid() bool           { return false }
func (*privateAliasWitness) close()                {}

func canCachePrivateAliasDirectory(_ *os.File) bool { return false }

func samePrivateAliasDirectory(left, right fs.FileInfo) bool {
	return os.SameFile(left, right) && left.ModTime().Equal(right.ModTime())
}
