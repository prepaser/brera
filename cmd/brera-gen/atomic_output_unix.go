//go:build !windows

package main

import (
	"errors"
	"os"
	"syscall"
)

func replaceGeneratedOutput(source, destination string) error {
	return os.Rename(source, destination)
}

func syncGeneratedOutputDirectory(path string) error {
	directory, err := os.Open(path)
	if err != nil {
		return err
	}
	defer directory.Close()
	err = directory.Sync()
	if errors.Is(err, syscall.EINVAL) || errors.Is(err, syscall.ENOTSUP) || errors.Is(err, syscall.EPERM) {
		return nil
	}
	return err
}
