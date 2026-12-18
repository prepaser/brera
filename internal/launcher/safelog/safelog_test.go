package safelog

import (
	"os"
	"path/filepath"
	"testing"
)

const testLogName = "player.log"

func TestOpenCreatesAndAppendsRegularLog(t *testing.T) {
	root := t.TempDir()
	for _, message := range []string{"first\n", "second\n"} {
		file, err := Open(root, testLogName)
		if err != nil {
			t.Fatal(err)
		}
		if _, err := file.WriteString(message); err != nil {
			file.Close()
			t.Fatal(err)
		}
		if err := file.Close(); err != nil {
			t.Fatal(err)
		}
	}
	data, err := os.ReadFile(filepath.Join(root, testLogName))
	if err != nil {
		t.Fatal(err)
	}
	if got := string(data); got != "first\nsecond\n" {
		t.Fatalf("log = %q", got)
	}
}

func TestOpenRejectsSymlink(t *testing.T) {
	root := t.TempDir()
	target := filepath.Join(root, "target")
	if err := os.WriteFile(target, []byte("unchanged"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink("target", filepath.Join(root, testLogName)); err != nil {
		t.Skipf("symlink unavailable: %v", err)
	}
	if file, err := Open(root, testLogName); err == nil {
		file.Close()
		t.Fatal("symlink log was opened")
	}
	data, err := os.ReadFile(target)
	if err != nil {
		t.Fatal(err)
	}
	if got := string(data); got != "unchanged" {
		t.Fatalf("symlink target changed to %q", got)
	}
}

func TestOpenRejectsRootEscape(t *testing.T) {
	if file, err := Open(t.TempDir(), "../outside.log"); err == nil {
		file.Close()
		t.Fatal("root-escaping log path was opened")
	}
}
