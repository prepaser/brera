package launcher

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"testing"
	"time"
)

func TestRequestCleanupQueuesAndWakes(t *testing.T) {
	root := t.TempDir()
	for i := 0; i < 65; i++ {
		if err := os.WriteFile(filepath.Join(root, fmt.Sprintf("file-%03d", i)), nil, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	quarantine := ".brera-delete-00000000000000000000000000000051.tmp"
	if err := os.Mkdir(filepath.Join(root, quarantine), 0o700); err != nil {
		t.Fatal(err)
	}
	opened, err := os.OpenRoot(root)
	if err != nil {
		t.Fatal(err)
	}
	s := &Server{root: opened, cleanupStop: make(chan struct{}), cleanupDone: make(chan struct{}), cleanupWake: make(chan struct{}, 1), cleanupTimer: time.NewTimer(standaloneLeaseGrace), cleanupArtifactsDone: true}
	defer func() {
		close(s.cleanupStop)
		<-s.cleanupDone
		s.cleanupTimer.Stop()
		_ = opened.Close()
	}()
	for range 2 {
		if s.cleanupDeleteQuarantinesAt(context.Background(), ".") {
			s.queueCleanupParent(".")
		}
	}
	if len(s.cleanupQueue) != 1 {
		t.Fatalf("queued parents = %v", s.cleanupQueue)
	}
	if _, err := os.Stat(filepath.Join(root, quarantine)); err != nil {
		t.Fatalf("request unexpectedly changed quarantine: %v", err)
	}
	s.startCleanupRunner()
	deadline := time.Now().Add(3 * time.Second)
	for time.Now().Before(deadline) {
		if _, err := os.Stat(filepath.Join(root, quarantine)); os.IsNotExist(err) {
			return
		}
		time.Sleep(time.Millisecond)
	}
	t.Fatal("queued cleanup did not run")
}

func TestRequestCleanupHonorsCanceledContext(t *testing.T) {
	root := t.TempDir()
	opened, err := os.OpenRoot(root)
	if err != nil {
		t.Fatal(err)
	}
	defer opened.Close()
	s := &Server{root: opened, cleanupStop: make(chan struct{}), cleanupWake: make(chan struct{}, 1)}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	s.cleanupDeleteQuarantinesAt(ctx, ".")
	if len(s.cleanupQueue) != 0 {
		t.Fatalf("canceled cleanup queued work: %v", s.cleanupQueue)
	}
}
