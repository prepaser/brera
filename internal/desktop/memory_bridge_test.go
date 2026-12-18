package desktop

import (
	"errors"
	"strings"
	"testing"
	"time"
)

func TestBridgeGetMemoryUsageAuthenticatesSessionAndReturnsExactDecimal(t *testing.T) {
	b, _ := testBridge(t, t.TempDir())
	b.measureMemory = func(current func() bool) (int64, error) {
		if !current() {
			return 0, errMemoryUsageCancelled
		}
		return 9_007_199_254_740_993, nil
	}
	beginPage(t, b, "page-one")
	if _, err := b.getMemoryUsage("wrong", "page-one"); err == nil {
		t.Fatal("accepted an invalid nonce")
	}
	if _, err := b.getMemoryUsage(b.nonce, ""); err == nil {
		t.Fatal("accepted an empty page session")
	}
	if _, err := b.getMemoryUsage(b.nonce, strings.Repeat("x", desktopSessionIDLimit+1)); err == nil {
		t.Fatal("accepted an oversized page session")
	}
	if _, err := b.getMemoryUsage(b.nonce, "stale-page"); err == nil {
		t.Fatal("accepted a stale page session")
	}
	value, err := b.getMemoryUsage(b.nonce, "page-one")
	if err != nil || value != "9007199254740993" {
		t.Fatalf("memory usage = %q, %v", value, err)
	}
}

func TestBridgeGetMemoryUsageCancelsWhenPageSessionChangesOrCloses(t *testing.T) {
	for _, closeBridge := range []bool{false, true} {
		name := "session change"
		if closeBridge {
			name = "bridge close"
		}
		t.Run(name, func(t *testing.T) {
			b, _ := testBridge(t, t.TempDir())
			beginPage(t, b, "page-one")
			entered := make(chan struct{})
			release := make(chan struct{})
			b.measureMemory = func(current func() bool) (int64, error) {
				close(entered)
				<-release
				if !current() {
					return 0, errMemoryUsageCancelled
				}
				return 1, nil
			}
			done := make(chan error, 1)
			go func() {
				_, err := b.getMemoryUsage(b.nonce, "page-one")
				done <- err
			}()
			select {
			case <-entered:
			case <-time.After(time.Second):
				t.Fatal("memory measurement did not start")
			}
			if closeBridge {
				b.stop()
			} else {
				beginPage(t, b, "page-two")
			}
			close(release)
			select {
			case err := <-done:
				if !errors.Is(err, errMemoryUsageCancelled) {
					t.Fatalf("memory request error = %v", err)
				}
			case <-time.After(time.Second):
				t.Fatal("memory request did not cancel")
			}
		})
	}
}

func TestBridgeRestartWaitsForAndCancelsMemoryMeasurement(t *testing.T) {
	b, _ := testBridge(t, t.TempDir())
	beginPage(t, b, "page-one")
	entered := make(chan struct{})
	release := make(chan struct{})
	b.measureMemory = func(current func() bool) (int64, error) {
		close(entered)
		<-release
		if !current() {
			return 0, errMemoryUsageCancelled
		}
		return 1, nil
	}
	usageDone := make(chan error, 1)
	go func() {
		_, err := b.getMemoryUsage(b.nonce, "page-one")
		usageDone <- err
	}()
	select {
	case <-entered:
	case <-time.After(time.Second):
		t.Fatal("memory measurement did not start")
	}
	restarted := make(chan struct{}, 1)
	b.restart = func(RestartContext) error { restarted <- struct{}{}; return nil }
	b.terminate = func() {}
	request := `{"project":{"kind":"url","name":"game","url":"https://example.test/"},"extension":null,"restarted":true}`
	restartDone := make(chan error, 1)
	go func() { restartDone <- b.restartProcess(request, b.nonce, "page-one") }()
	waitFor(t, func() bool {
		b.mu.Lock()
		defer b.mu.Unlock()
		return b.restarting
	})
	select {
	case <-restarted:
		t.Fatal("restart proceeded before memory measurement drained")
	case <-time.After(20 * time.Millisecond):
	}
	close(release)
	if err := <-usageDone; !errors.Is(err, errMemoryUsageCancelled) {
		t.Fatalf("memory request error = %v", err)
	}
	select {
	case err := <-restartDone:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(time.Second):
		t.Fatal("restart did not proceed after memory measurement drained")
	}
	select {
	case <-restarted:
	default:
		t.Fatal("restart process was not started")
	}
}

func TestPlayerMemoryUsageRequiresInitializedBoundedSession(t *testing.T) {
	b, _ := testBridge(t, t.TempDir())
	b.playerMode = true
	if err := b.begin(strings.Repeat("p", desktopSessionIDLimit+1), b.nonce); err == nil {
		t.Fatal("accepted an oversized player page session")
	}
	if err := b.begin("1:player-page", b.nonce); err != nil {
		t.Fatal(err)
	}
	b.measureMemory = func(current func() bool) (int64, error) {
		if !current() {
			return 0, errMemoryUsageCancelled
		}
		return 42, nil
	}
	if value, err := b.getMemoryUsage(b.nonce, "stale-player-page"); err == nil || value != "" {
		t.Fatalf("stale player session returned %q, %v", value, err)
	}
	if value, err := b.getMemoryUsage(b.nonce, "1:player-page"); err != nil || value != "42" {
		t.Fatalf("player memory usage = %q, %v", value, err)
	}
}
