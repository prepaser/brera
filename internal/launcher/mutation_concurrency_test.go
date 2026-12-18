package launcher

import (
	"bufio"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"sync"
	"testing"
	"time"
)

const mutationChildRoot = "BRERA_TEST_MUTATION_CHILD_ROOT"

func TestMutationChildServer(t *testing.T) {
	root := os.Getenv(mutationChildRoot)
	if root == "" {
		t.Skip("helper process")
	}
	s, err := Start(context.Background(), Config{Root: root, HTML: []byte("player"), WindowOwned: true})
	if err != nil {
		t.Fatal(err)
	}
	defer s.Close()
	fmt.Println("SERVER", s.URL())
	_, _ = io.Copy(io.Discard, os.Stdin)
}

func startMutationChild(t *testing.T, ctx context.Context, root, name string) string {
	t.Helper()
	child := exec.CommandContext(ctx, os.Args[0], "-test.run=^TestMutationChildServer$")
	child.Env = append(os.Environ(), mutationChildRoot+"="+root)
	input, err := child.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	output, err := child.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := child.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = input.Close(); _ = child.Wait() })
	line, err := bufio.NewReader(output).ReadString('\n')
	if err != nil || !strings.HasPrefix(line, "SERVER ") {
		t.Fatalf("child startup %q: %v", line, err)
	}
	url := strings.TrimSpace(strings.TrimPrefix(line, "SERVER "))
	return url[:strings.LastIndex(url, "/")+1] + name
}

type signalingReader struct {
	io.Reader
	once    sync.Once
	started chan struct{}
}

func (r *signalingReader) Read(p []byte) (int, error) {
	n, err := r.Reader.Read(p)
	if n > 0 {
		r.once.Do(func() { close(r.started) })
	}
	return n, err
}

func TestConditionalPutAcrossProcesses(t *testing.T) {
	parent := t.TempDir()
	root := filepath.Join(parent, "root")
	if err := os.Mkdir(root, 0o700); err != nil {
		t.Fatal(err)
	}
	alias := filepath.Join(parent, "alias")
	if err := os.Symlink(root, alias); err != nil {
		alias = root
	}
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	urls := []string{
		startMutationChild(t, ctx, root, "shared.sav"),
		startMutationChild(t, ctx, alias, "shared.sav"),
	}
	transport := &http.Transport{ExpectContinueTimeout: 2 * time.Second}
	defer transport.CloseIdleConnections()
	client := &http.Client{Transport: transport, Timeout: 10 * time.Second}
	for _, existing := range []bool{false, true} {
		t.Run(fmt.Sprintf("existing=%t", existing), func(t *testing.T) {
			name := filepath.Join(root, "shared.sav")
			_ = os.Remove(name)
			headers := map[string]string{"If-None-Match": "*"}
			if existing {
				if err := os.WriteFile(name, []byte("original"), 0o600); err != nil {
					t.Fatal(err)
				}
				response, err := client.Head(urls[0])
				if err != nil {
					t.Fatal(err)
				}
				headers = map[string]string{"If-Match": response.Header.Get("ETag")}
				_ = response.Body.Close()
				if headers["If-Match"] == "" {
					t.Fatal("missing original ETag")
				}
			}
			opened, err := os.OpenRoot(root)
			if err != nil {
				t.Fatal(err)
			}
			defer opened.Close()
			release, err := lockMutation(ctx, opened)
			if err != nil {
				t.Fatal(err)
			}
			released := false
			defer func() {
				if !released {
					release()
				}
			}()
			type result struct {
				status  int
				etag    string
				payload string
				err     error
			}
			results := make(chan result, 2)
			readers := make([]*signalingReader, 0, 2)
			for i, url := range urls {
				payload := fmt.Sprintf("writer-%d", i)
				reader := &signalingReader{Reader: strings.NewReader(payload), started: make(chan struct{})}
				readers = append(readers, reader)
				go func() {
					request, err := http.NewRequestWithContext(ctx, http.MethodPut, url, reader)
					if err != nil {
						results <- result{err: err}
						return
					}
					request.ContentLength = int64(len(payload))
					request.Header.Set("Expect", "100-continue")
					for key, value := range headers {
						request.Header.Set(key, value)
					}
					response, err := client.Do(request)
					if err != nil {
						results <- result{err: err}
						return
					}
					_, _ = io.Copy(io.Discard, response.Body)
					_ = response.Body.Close()
					results <- result{status: response.StatusCode, etag: response.Header.Get("ETag"), payload: payload}
				}()
			}
			for _, reader := range readers {
				select {
				case <-reader.started:
				case <-ctx.Done():
					t.Fatal(ctx.Err())
				}
			}
			release()
			released = true
			var success *result
			for range 2 {
				r := <-results
				if r.err != nil {
					t.Fatal(r.err)
				}
				want := http.StatusCreated
				if existing {
					want = http.StatusNoContent
				}
				if r.status == want {
					if success != nil {
						t.Fatal("both conditional writes succeeded")
					}
					copy := r
					success = &copy
				} else if r.status != http.StatusPreconditionFailed {
					t.Fatalf("unexpected status %d", r.status)
				}
			}
			if success == nil {
				t.Fatal("neither conditional write succeeded")
			}
			sum := sha256.Sum256([]byte(success.payload))
			if success.etag != `"sha256-`+hex.EncodeToString(sum[:])+`"` {
				t.Fatalf("wrong published ETag %q", success.etag)
			}
			content, err := os.ReadFile(name)
			if err != nil || string(content) != success.payload {
				t.Fatalf("content %q: %v", content, err)
			}
		})
	}
}

func TestMutationLockCanBeCancelled(t *testing.T) {
	root, err := os.OpenRoot(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	release, err := lockMutation(context.Background(), root)
	if err != nil {
		t.Fatal(err)
	}
	defer release()
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Millisecond)
	defer cancel()
	done := make(chan error, 1)
	go func() {
		unlock, err := lockMutation(ctx, root)
		if err == nil {
			unlock()
		}
		done <- err
	}()
	if err := <-done; !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("lock error = %v", err)
	}
}

func TestRenameNoReplacePreservesExistingDestination(t *testing.T) {
	directory := t.TempDir()
	root, err := os.OpenRoot(directory)
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	for _, entry := range []struct{ name, value string }{{"source", "source"}, {"destination", "destination"}} {
		if err := os.WriteFile(filepath.Join(directory, entry.name), []byte(entry.value), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	if err := renameNoReplace(root, "source", "destination"); !errors.Is(err, fs.ErrExist) {
		t.Fatalf("rename error = %v", err)
	}
	for _, entry := range []struct{ name, value string }{{"source", "source"}, {"destination", "destination"}} {
		got, err := os.ReadFile(filepath.Join(directory, entry.name))
		if err != nil || string(got) != entry.value {
			t.Fatalf("%s = %q, %v", entry.name, got, err)
		}
	}
}

func TestMoveNoOverwriteAcrossMounts(t *testing.T) {
	root := t.TempDir()
	for _, name := range []string{"first", "second"} {
		if err := os.WriteFile(filepath.Join(root, name), []byte(name), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	servers := []*Server{startTestServer(t, root, Config{WindowOwned: true}), startTestServer(t, root, Config{WindowOwned: true})}
	type result struct {
		status int
		source string
	}
	results := make(chan result, 2)
	start := make(chan struct{})
	for i, server := range servers {
		go func() {
			source := []string{"first", "second"}[i]
			base := server.URL()[:strings.LastIndex(server.URL(), "/")+1]
			request, err := http.NewRequest(methodMove, base+source, nil)
			if err != nil {
				results <- result{status: 0, source: source}
				return
			}
			request.Header.Set("Destination", base+"destination")
			request.Header.Set("Overwrite", "F")
			<-start
			response, err := http.DefaultClient.Do(request)
			if err != nil {
				results <- result{status: 0, source: source}
				return
			}
			_, _ = io.Copy(io.Discard, response.Body)
			_ = response.Body.Close()
			results <- result{status: response.StatusCode, source: source}
		}()
	}
	close(start)
	var winner, loser string
	for range 2 {
		r := <-results
		switch r.status {
		case http.StatusCreated:
			if winner != "" {
				t.Fatal("both no-overwrite moves succeeded")
			}
			winner = r.source
		case http.StatusPreconditionFailed:
			loser = r.source
		default:
			t.Fatalf("MOVE %s returned %d", r.source, r.status)
		}
	}
	if winner == "" || loser == "" {
		t.Fatalf("winner=%q loser=%q", winner, loser)
	}
	for _, entry := range []struct{ name, value string }{{"destination", winner}, {loser, loser}} {
		got, err := os.ReadFile(filepath.Join(root, entry.name))
		if err != nil || string(got) != entry.value {
			t.Fatalf("%s = %q, %v", entry.name, got, err)
		}
	}
}

func TestRenameDirectoryNoReplace(t *testing.T) {
	if runtime.GOOS != "linux" && runtime.GOOS != "darwin" && runtime.GOOS != "windows" {
		t.Skip("atomic directory rename is unavailable")
	}
	directory := t.TempDir()
	for _, name := range []string{"source", "destination"} {
		if err := os.Mkdir(filepath.Join(directory, name), 0o700); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.WriteFile(filepath.Join(directory, "source", "data"), []byte("kept"), 0o600); err != nil {
		t.Fatal(err)
	}
	root, err := os.OpenRoot(directory)
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	if err := renameNoReplace(root, "source", "destination"); !errors.Is(err, fs.ErrExist) {
		t.Fatalf("rename collision = %v", err)
	}
	if err := os.Remove(filepath.Join(directory, "destination")); err != nil {
		t.Fatal(err)
	}
	if err := renameNoReplace(root, "source", "destination"); err != nil {
		t.Fatal(err)
	}
	got, err := os.ReadFile(filepath.Join(directory, "destination", "data"))
	if err != nil || string(got) != "kept" {
		t.Fatalf("moved data = %q, %v", got, err)
	}
}

func TestRecoveryWaitsForMutationOnAnotherMount(t *testing.T) {
	rootPath := t.TempDir()
	backup := ".brera-backup-00000000000000000000000000000001.tmp"
	marker := backup + ".meta"
	if err := os.WriteFile(filepath.Join(rootPath, backup), []byte("original"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(rootPath, marker), []byte("c2F2ZS5zYXY"), 0o600); err != nil {
		t.Fatal(err)
	}
	root, err := os.OpenRoot(rootPath)
	if err != nil {
		t.Fatal(err)
	}
	defer root.Close()
	directory, err := root.Open(".")
	if err != nil {
		t.Fatal(err)
	}
	entries, err := directory.ReadDir(-1)
	_ = directory.Close()
	if err != nil {
		t.Fatal(err)
	}
	for _, entry := range entries {
		if entry.Name() != marker {
			continue
		}
		captured, readErr := entry.Info()
		current, statErr := root.Lstat(marker)
		if readErr != nil || statErr != nil {
			t.Fatalf("read marker identity: %v / %v", readErr, statErr)
		}
		if !os.SameFile(captured, current) {
			t.Skip("filesystem does not expose comparable directory entry identities")
		}
	}
	server := startTestServer(t, rootPath, Config{WindowOwned: true})
	release, err := lockMutation(context.Background(), root)
	if err != nil {
		t.Fatal(err)
	}
	released := false
	defer func() {
		if !released {
			release()
		}
	}()
	done := make(chan struct{})
	go func() { server.cleanupLeaseBatch(); close(done) }()
	select {
	case <-done:
	case <-time.After(time.Second):
		t.Fatal("cleanup did not yield to active mutation")
	}
	if _, err := os.Stat(filepath.Join(rootPath, "save.sav")); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("recovered during mutation: %v", err)
	}
	release()
	released = true
	for range 100 {
		if server.cleanupLeaseBatch() {
			break
		}
	}
	got, err := os.ReadFile(filepath.Join(rootPath, "save.sav"))
	if err != nil || string(got) != "original" {
		entries, _ := os.ReadDir(rootPath)
		t.Fatalf("recovered %q: %v; entries: %v", got, err, entries)
	}
}

func TestConditionalPutAcrossOverlappingRoots(t *testing.T) {
	parent := t.TempDir()
	child := filepath.Join(parent, "child")
	if err := os.Mkdir(child, 0o700); err != nil {
		t.Fatal(err)
	}
	name := filepath.Join(child, "shared.sav")
	if err := os.WriteFile(name, []byte("original"), 0o600); err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(context.Background(), 20*time.Second)
	defer cancel()
	urls := []string{
		startMutationChild(t, ctx, parent, "child/shared.sav"),
		startMutationChild(t, ctx, child, "shared.sav"),
	}
	opened, err := os.OpenRoot(parent)
	if err != nil {
		t.Fatal(err)
	}
	defer opened.Close()
	release, err := lockMutation(ctx, opened)
	if err != nil {
		t.Fatal(err)
	}
	released := false
	defer func() {
		if !released {
			release()
		}
	}()
	sum := sha256.Sum256([]byte("original"))
	etag := fmt.Sprintf(`"sha256-%x"`, sum)
	type result struct {
		status  int
		payload string
		err     error
	}
	results := make(chan result, 2)
	readers := make([]*signalingReader, 0, 2)
	client := &http.Client{Timeout: 10 * time.Second}
	for index, url := range urls {
		payload := fmt.Sprintf("writer-%d", index)
		reader := &signalingReader{Reader: strings.NewReader(payload), started: make(chan struct{})}
		readers = append(readers, reader)
		go func() {
			request, err := http.NewRequestWithContext(ctx, http.MethodPut, url, reader)
			if err != nil {
				results <- result{err: err}
				return
			}
			request.ContentLength = int64(len(payload))
			request.Header.Set(headerIfMatch, etag)
			response, err := client.Do(request)
			if err != nil {
				results <- result{err: err}
				return
			}
			_ = response.Body.Close()
			results <- result{status: response.StatusCode, payload: payload}
		}()
	}
	for _, reader := range readers {
		select {
		case <-reader.started:
		case <-ctx.Done():
			t.Fatal(ctx.Err())
		}
	}
	deadline := time.Now().Add(5 * time.Second)
	for {
		select {
		case early := <-results:
			t.Fatalf("write passed coordinator while held: %+v", early)
		default:
		}
		entries, err := os.ReadDir(child)
		if err != nil {
			t.Fatal(err)
		}
		staged := 0
		for _, entry := range entries {
			if isPutTempName(entry.Name()) {
				if info, err := entry.Info(); err == nil && info.Size() == int64(len("writer-0")) {
					staged++
				}
			}
		}
		if staged == 2 {
			break
		}
		if time.Now().After(deadline) {
			t.Fatal("both writes did not stage")
		}
		time.Sleep(5 * time.Millisecond)
	}
	release()
	released = true
	var winner string
	for range 2 {
		result := <-results
		if result.err != nil {
			t.Fatal(result.err)
		}
		if result.status == http.StatusNoContent {
			if winner != "" {
				t.Fatal("both conditional writes succeeded")
			}
			winner = result.payload
		} else if result.status != http.StatusPreconditionFailed {
			t.Fatalf("unexpected status %d", result.status)
		}
	}
	if winner == "" {
		t.Fatal("neither conditional write succeeded")
	}
	if data, err := os.ReadFile(name); err != nil || string(data) != winner {
		t.Fatalf("content %q, %v; winner %q", data, err, winner)
	}
}
