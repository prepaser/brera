package launcher

import (
	"context"
	"crypto/sha256"
	"encoding/base64"
	"errors"
	"fmt"
	"io/fs"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func trackedBackupFixture(t *testing.T, directory bool) (*Server, string, string, string) {
	t.Helper()
	root := t.TempDir()
	if err := os.Mkdir(filepath.Join(root, "save"), 0o700); err != nil {
		t.Fatal(err)
	}
	destination := "save/data.sav"
	backup := "save/.brera-backup-00000000000000000000000000000021.tmp"
	marker := backupMarkerName(backup)
	backupPath := filepath.Join(root, filepath.FromSlash(backup))
	if directory {
		if err := os.Mkdir(backupPath, 0o700); err != nil {
			t.Fatal(err)
		}
		backupPath = filepath.Join(backupPath, "old")
	}
	if err := os.WriteFile(backupPath, []byte("old"), 0o600); err != nil {
		t.Fatal(err)
	}
	metadata := base64.RawURLEncoding.EncodeToString([]byte(destination))
	if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(marker)), []byte(metadata), 0o600); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	s.cleanupMu.Lock()
	t.Cleanup(s.cleanupMu.Unlock)
	return s, root, backup, marker
}

func TestReadsRecoverTrackedBackup(t *testing.T) {
	for _, method := range []string{http.MethodGet, http.MethodHead, methodPropfind, "listing"} {
		t.Run(method, func(t *testing.T) {
			s, _, _, _ := trackedBackupFixture(t, false)
			requestMethod, target := method, "save/data.sav"
			headers := map[string]string{"Depth": "0"}
			if method == "listing" {
				requestMethod, target, headers["Depth"] = methodPropfind, "save/", "1"
			}
			response := do(t, s, requestMethod, target, nil, headers)
			want := http.StatusOK
			if requestMethod == methodPropfind {
				want = http.StatusMultiStatus
			}
			body := status(t, response, want)
			if method == "listing" && !strings.Contains(body, "data.sav") {
				t.Fatal("recovered file missing from directory listing")
			}
		})
	}
}

func TestRestoreBackupPreservesRecreatedDestination(t *testing.T) {
	s, root, backup, marker := trackedBackupFixture(t, false)
	destination := "save/data.sav"
	if err := os.WriteFile(filepath.Join(root, destination), []byte("recreated"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := s.restoreBackup(backup, destination, marker); err == nil {
		t.Fatal("restore replaced an existing destination")
	}
	for name, want := range map[string]string{destination: "recreated", backup: "old"} {
		if got, err := os.ReadFile(filepath.Join(root, filepath.FromSlash(name))); err != nil || string(got) != want {
			t.Fatalf("%s = %q, %v", name, got, err)
		}
	}
	if _, err := os.Lstat(filepath.Join(root, filepath.FromSlash(marker))); err != nil {
		t.Fatalf("marker was removed: %v", err)
	}
	if err := os.Remove(filepath.Join(root, destination)); err != nil {
		t.Fatal(err)
	}
	if err := s.restoreBackup(backup, destination, marker); err != nil {
		t.Fatal(err)
	}
	if got, err := os.ReadFile(filepath.Join(root, destination)); err != nil || string(got) != "old" {
		t.Fatalf("restored destination = %q, %v", got, err)
	}
}

func TestMutationRecoversPendingBackupBeforePreconditions(t *testing.T) {
	t.Run("conditional create", func(t *testing.T) {
		s, root, backup, marker := trackedBackupFixture(t, false)
		status(t, do(t, s, http.MethodPut, "save/data.sav", strings.NewReader("new"), map[string]string{headerIfNoneMatch: "*"}), http.StatusPreconditionFailed)
		if got, err := os.ReadFile(filepath.Join(root, "save", "data.sav")); err != nil || string(got) != "old" {
			t.Fatalf("restored destination = %q, %v", got, err)
		}
		for _, artifact := range []string{backup, marker} {
			if _, err := os.Lstat(filepath.Join(root, filepath.FromSlash(artifact))); !errors.Is(err, fs.ErrNotExist) {
				t.Fatalf("recovered artifact %s: %v", artifact, err)
			}
		}
	})
	t.Run("conditional replace", func(t *testing.T) {
		s, root, _, _ := trackedBackupFixture(t, false)
		sum := sha256.Sum256([]byte("old"))
		etag := fmt.Sprintf(`"sha256-%x"`, sum)
		status(t, do(t, s, http.MethodPut, "save/data.sav", strings.NewReader("new"), map[string]string{headerIfMatch: etag}), http.StatusNoContent)
		if got, err := os.ReadFile(filepath.Join(root, "save", "data.sav")); err != nil || string(got) != "new" {
			t.Fatalf("replaced destination = %q, %v", got, err)
		}
	})
	t.Run("move without overwrite", func(t *testing.T) {
		s, root, _, _ := trackedBackupFixture(t, false)
		if err := os.WriteFile(filepath.Join(root, "source"), []byte("incoming"), 0o600); err != nil {
			t.Fatal(err)
		}
		base := s.URL()[:strings.LastIndex(s.URL(), "/")+1]
		status(t, do(t, s, methodMove, "source", nil, map[string]string{"Destination": base + "save/data.sav", "Overwrite": "F"}), http.StatusPreconditionFailed)
		for name, want := range map[string]string{"source": "incoming", "save/data.sav": "old"} {
			if got, err := os.ReadFile(filepath.Join(root, filepath.FromSlash(name))); err != nil || string(got) != want {
				t.Fatalf("%s = %q, %v", name, got, err)
			}
		}
	})
	t.Run("collection create", func(t *testing.T) {
		s, root, _, _ := trackedBackupFixture(t, true)
		status(t, do(t, s, methodMkcol, "save/data.sav", nil, map[string]string{headerIfNoneMatch: "*"}), http.StatusPreconditionFailed)
		if got, err := os.ReadFile(filepath.Join(root, "save", "data.sav", "old")); err != nil || string(got) != "old" {
			t.Fatalf("restored collection = %q, %v", got, err)
		}
	})
}

func TestMutationPreservesAmbiguousPendingBackups(t *testing.T) {
	for _, invalid := range []bool{false, true} {
		t.Run(fmt.Sprintf("invalid=%t", invalid), func(t *testing.T) {
			s, root, backup, marker := trackedBackupFixture(t, false)
			if invalid {
				if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(marker)), []byte("invalid marker"), 0o600); err != nil {
					t.Fatal(err)
				}
			} else {
				other := "save/.brera-backup-00000000000000000000000000000022.tmp"
				if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(other)), []byte("other"), 0o600); err != nil {
					t.Fatal(err)
				}
				metadata := base64.RawURLEncoding.EncodeToString([]byte("save/data.sav"))
				if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(backupMarkerName(other))), []byte(metadata), 0o600); err != nil {
					t.Fatal(err)
				}
			}
			status(t, do(t, s, http.MethodPut, "save/data.sav", strings.NewReader("new"), map[string]string{headerIfNoneMatch: "*"}), http.StatusServiceUnavailable)
			if got, err := os.ReadFile(filepath.Join(root, filepath.FromSlash(backup))); err != nil || string(got) != "old" {
				t.Fatalf("backup = %q, %v", got, err)
			}
			if _, err := os.Lstat(filepath.Join(root, "save", "data.sav")); !errors.Is(err, fs.ErrNotExist) {
				t.Fatalf("destination unexpectedly exists: %v", err)
			}
			if !invalid {
				other := "save/.brera-backup-00000000000000000000000000000022.tmp"
				s.mu.Lock()
				s.recoverBackupMarkerLocked(context.Background(), marker)
				s.recoverBackupMarkerLocked(context.Background(), backupMarkerName(other))
				s.mu.Unlock()
				for _, artifact := range []string{backup, other} {
					if _, err := os.Lstat(filepath.Join(root, filepath.FromSlash(artifact))); err != nil {
						t.Fatalf("ambiguous backup %s was removed: %v", artifact, err)
					}
				}
				if _, err := os.Lstat(filepath.Join(root, "save", "data.sav")); !errors.Is(err, fs.ErrNotExist) {
					t.Fatalf("ambiguous destination unexpectedly restored: %v", err)
				}
				if err := os.WriteFile(filepath.Join(root, "save", "data.sav"), []byte("other writer"), 0o600); err != nil {
					t.Fatal(err)
				}
				s.mu.Lock()
				s.recoverBackupMarkerLocked(context.Background(), marker)
				s.recoverBackupMarkerLocked(context.Background(), backupMarkerName(other))
				s.mu.Unlock()
				for _, artifact := range []string{backup, other} {
					if _, err := os.Lstat(filepath.Join(root, filepath.FromSlash(artifact))); err != nil {
						t.Fatalf("ambiguous backup %s was removed after destination appeared: %v", artifact, err)
					}
				}
			}
		})
	}
}

func TestMutationRecoversCaseVariantWithoutMergingDistinctFiles(t *testing.T) {
	s, root, _, _ := trackedBackupFixture(t, false)
	probe := filepath.Join(root, "case-probe")
	if err := os.WriteFile(probe, []byte("probe"), 0o600); err != nil {
		t.Fatal(err)
	}
	_, err := os.Stat(filepath.Join(root, "CASE-PROBE"))
	caseInsensitive := err == nil
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		t.Fatal(err)
	}
	if err := os.Remove(probe); err != nil {
		t.Fatal(err)
	}
	name := "save/DATA.SAV"
	want := http.StatusCreated
	if caseInsensitive {
		name = "SAVE/DATA.SAV"
		want = http.StatusPreconditionFailed
	}
	status(t, do(t, s, http.MethodPut, name, strings.NewReader("new"), map[string]string{headerIfNoneMatch: "*"}), want)
	if got, err := os.ReadFile(filepath.Join(root, "save", "data.sav")); err != nil || string(got) != "old" {
		t.Fatalf("restored original = %q, %v", got, err)
	}
	if !caseInsensitive {
		if got, err := os.ReadFile(filepath.Join(root, "save", "DATA.SAV")); err != nil || string(got) != "new" {
			t.Fatalf("distinct destination = %q, %v", got, err)
		}
	}
}

func TestMutationRecoversUnrelatedPendingBackupBeforeCreate(t *testing.T) {
	s, root, backup, _ := trackedBackupFixture(t, false)
	status(t, do(t, s, http.MethodPut, "save/other.sav", strings.NewReader("new"), map[string]string{headerIfNoneMatch: "*"}), http.StatusCreated)
	if _, err := os.Lstat(filepath.Join(root, filepath.FromSlash(backup))); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("recovered backup remains: %v", err)
	}
	if got, err := os.ReadFile(filepath.Join(root, "save", "data.sav")); err != nil || string(got) != "old" {
		t.Fatalf("restored destination = %q, %v", got, err)
	}
}

func unknownRootBackupFixture(t *testing.T) (*Server, string, string) {
	t.Helper()
	parent := t.TempDir()
	root := filepath.Join(parent, "child")
	if err := os.MkdirAll(filepath.Join(root, "save"), 0o700); err != nil {
		t.Fatal(err)
	}
	backup := "save/.brera-backup-00000000000000000000000000000031.tmp"
	if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(backup)), []byte("old"), 0o600); err != nil {
		t.Fatal(err)
	}
	metadata := base64.RawURLEncoding.EncodeToString([]byte("child/save/data.sav"))
	if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(backupMarkerName(backup))), []byte(metadata), 0o600); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	s.cleanupMu.Lock()
	t.Cleanup(s.cleanupMu.Unlock)
	return s, root, backup
}

func TestMutationRecoversBackupFromAnotherRoot(t *testing.T) {
	s, root, backup := unknownRootBackupFixture(t)
	status(t, do(t, s, http.MethodPut, "save/data.sav", strings.NewReader("new"), map[string]string{headerIfNoneMatch: "*"}), http.StatusPreconditionFailed)
	if _, err := os.Lstat(filepath.Join(root, filepath.FromSlash(backup))); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("recovered backup remains: %v", err)
	}
	if got, err := os.ReadFile(filepath.Join(root, "save", "data.sav")); err != nil || string(got) != "old" {
		t.Fatalf("restored destination = %q, %v", got, err)
	}
}

func TestMutationRecoversOtherRootBackupBeforeUnrelatedCreate(t *testing.T) {
	s, root, backup := unknownRootBackupFixture(t)
	status(t, do(t, s, http.MethodPut, "save/other.sav", strings.NewReader("new"), map[string]string{headerIfNoneMatch: "*"}), http.StatusCreated)
	if _, err := os.Lstat(filepath.Join(root, filepath.FromSlash(backup))); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("recovered backup remains: %v", err)
	}
	if got, err := os.ReadFile(filepath.Join(root, "save", "data.sav")); err != nil || string(got) != "old" {
		t.Fatalf("restored destination = %q, %v", got, err)
	}
}

func TestBackgroundRecoveryPreservesRelocatedBackupWhenDestinationExists(t *testing.T) {
	s, root, backup := unknownRootBackupFixture(t)
	if err := os.WriteFile(filepath.Join(root, "save", "data.sav"), []byte("published"), 0o600); err != nil {
		t.Fatal(err)
	}
	s.mu.Lock()
	s.recoverBackupMarkerLocked(context.Background(), backupMarkerName(backup))
	s.mu.Unlock()
	if got, err := os.ReadFile(filepath.Join(root, filepath.FromSlash(backup))); err != nil || string(got) != "old" {
		t.Fatalf("ambiguous backup = %q, %v", got, err)
	}
	if got, err := os.ReadFile(filepath.Join(root, "save", "data.sav")); err != nil || string(got) != "published" {
		t.Fatalf("destination = %q, %v", got, err)
	}
}

func TestPutRecoversMissingParentBeforeInitialPrecondition(t *testing.T) {
	root := t.TempDir()
	backup := ".brera-backup-00000000000000000000000000000041.tmp"
	backupPath := filepath.Join(root, backup)
	if err := os.Mkdir(backupPath, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(backupPath, "old.sav"), []byte("old"), 0o600); err != nil {
		t.Fatal(err)
	}
	metadata := base64.RawURLEncoding.EncodeToString([]byte("save"))
	if err := os.WriteFile(filepath.Join(root, backupMarkerName(backup)), []byte(metadata), 0o600); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	s.cleanupMu.Lock()
	t.Cleanup(s.cleanupMu.Unlock)
	status(t, do(t, s, http.MethodPut, "save/new.sav", strings.NewReader("new"), map[string]string{headerIfNoneMatch: "*"}), http.StatusCreated)
	for name, want := range map[string]string{"old.sav": "old", "new.sav": "new"} {
		if got, err := os.ReadFile(filepath.Join(root, "save", name)); err != nil || string(got) != want {
			t.Fatalf("%s = %q, %v", name, got, err)
		}
	}
}

func TestBackgroundRecoveryRestoresMultipleMissingDestinations(t *testing.T) {
	s, root, backup, marker := trackedBackupFixture(t, false)
	other := "save/.brera-backup-00000000000000000000000000000042.tmp"
	if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(other)), []byte("other"), 0o600); err != nil {
		t.Fatal(err)
	}
	metadata := base64.RawURLEncoding.EncodeToString([]byte("save/other.sav"))
	if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(backupMarkerName(other))), []byte(metadata), 0o600); err != nil {
		t.Fatal(err)
	}
	status(t, do(t, s, http.MethodPut, "save/third.sav", strings.NewReader("new"), map[string]string{headerIfNoneMatch: "*"}), http.StatusCreated)
	s.mu.Lock()
	s.recoverBackupMarkerLocked(context.Background(), marker)
	s.recoverBackupMarkerLocked(context.Background(), backupMarkerName(other))
	s.mu.Unlock()
	for _, artifact := range []string{backup, other} {
		if _, err := os.Lstat(filepath.Join(root, filepath.FromSlash(artifact))); !errors.Is(err, fs.ErrNotExist) {
			t.Fatalf("recovered backup %s remains: %v", artifact, err)
		}
	}
	for target, want := range map[string]string{"data.sav": "old", "other.sav": "other", "third.sav": "new"} {
		if got, err := os.ReadFile(filepath.Join(root, "save", target)); err != nil || string(got) != want {
			t.Fatalf("target %s = %q, %v", target, got, err)
		}
	}
}

func TestBackgroundRecoveryRestoresIndependentMissingBackups(t *testing.T) {
	s, root, backup, marker := trackedBackupFixture(t, false)
	other := "save/.brera-backup-00000000000000000000000000000042.tmp"
	if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(other)), []byte("other"), 0o600); err != nil {
		t.Fatal(err)
	}
	metadata := base64.RawURLEncoding.EncodeToString([]byte("save/other.sav"))
	if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(backupMarkerName(other))), []byte(metadata), 0o600); err != nil {
		t.Fatal(err)
	}
	s.mu.Lock()
	s.recoverBackupMarkerLocked(context.Background(), marker)
	s.recoverBackupMarkerLocked(context.Background(), backupMarkerName(other))
	s.mu.Unlock()
	for _, artifact := range []string{backup, other} {
		if _, err := os.Lstat(filepath.Join(root, filepath.FromSlash(artifact))); !errors.Is(err, fs.ErrNotExist) {
			t.Fatalf("recovered backup %s remains: %v", artifact, err)
		}
	}
	for target, want := range map[string]string{"data.sav": "old", "other.sav": "other"} {
		if got, err := os.ReadFile(filepath.Join(root, "save", target)); err != nil || string(got) != want {
			t.Fatalf("target %s = %q, %v", target, got, err)
		}
	}
}

func TestBackgroundRecoveryRestoresIndependentBackupAndRetainsAmbiguousOne(t *testing.T) {
	s, root, backup, marker := trackedBackupFixture(t, false)
	other := "save/.brera-backup-00000000000000000000000000000043.tmp"
	if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(other)), []byte("previous"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, "save", "published.sav"), []byte("published"), 0o600); err != nil {
		t.Fatal(err)
	}
	metadata := base64.RawURLEncoding.EncodeToString([]byte("save/published.sav"))
	if err := os.WriteFile(filepath.Join(root, filepath.FromSlash(backupMarkerName(other))), []byte(metadata), 0o600); err != nil {
		t.Fatal(err)
	}
	s.mu.Lock()
	s.recoverBackupMarkerLocked(context.Background(), backupMarkerName(other))
	s.recoverBackupMarkerLocked(context.Background(), marker)
	s.mu.Unlock()
	if _, err := os.Lstat(filepath.Join(root, filepath.FromSlash(backup))); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("restored backup remains: %v", err)
	}
	if got, err := os.ReadFile(filepath.Join(root, filepath.FromSlash(other))); err != nil || string(got) != "previous" {
		t.Fatalf("ambiguous backup = %q, %v", got, err)
	}
	for name, want := range map[string]string{"data.sav": "old", "published.sav": "published"} {
		if got, err := os.ReadFile(filepath.Join(root, "save", name)); err != nil || string(got) != want {
			t.Fatalf("%s = %q, %v", name, got, err)
		}
	}
}

func TestMovedDirectoryRecoversRelocatedBackup(t *testing.T) {
	s, root, backup, _ := trackedBackupFixture(t, false)
	base := s.URL()[:strings.LastIndex(s.URL(), "/")+1]
	status(t, do(t, s, methodMove, "save", nil, map[string]string{"Destination": base + "moved", "Overwrite": "F"}), http.StatusCreated)
	movedBackup := "moved/" + filepath.Base(backup)
	s.mu.Lock()
	s.recoverBackupMarkerLocked(context.Background(), backupMarkerName(movedBackup))
	s.mu.Unlock()
	if got, err := os.ReadFile(filepath.Join(root, "moved", "data.sav")); err != nil || string(got) != "old" {
		t.Fatalf("moved recovery = %q, %v", got, err)
	}
	if _, err := os.Lstat(filepath.Join(root, filepath.FromSlash(movedBackup))); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("moved backup remains: %v", err)
	}
}

func TestDeleteDirectoryWaitsForTrackedBackupRecovery(t *testing.T) {
	s, root, backup, marker := trackedBackupFixture(t, false)
	status(t, do(t, s, http.MethodDelete, "save", nil, nil), http.StatusServiceUnavailable)
	if got, err := os.ReadFile(filepath.Join(root, filepath.FromSlash(backup))); err != nil || string(got) != "old" {
		t.Fatalf("unresolved backup = %q, %v", got, err)
	}
	s.mu.Lock()
	s.recoverBackupMarkerLocked(context.Background(), marker)
	s.mu.Unlock()
	if got, err := os.ReadFile(filepath.Join(root, "save", "data.sav")); err != nil || string(got) != "old" {
		t.Fatalf("recovered destination = %q, %v", got, err)
	}
	status(t, do(t, s, http.MethodDelete, "save", nil, nil), http.StatusNoContent)
	if _, err := os.Lstat(filepath.Join(root, "save")); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("deleted directory remains: %v", err)
	}
}

func TestDeleteQuarantineWithTrackedBackupIsRetained(t *testing.T) {
	root := t.TempDir()
	quarantine := ".brera-delete-00000000000000000000000000000051.tmp"
	backup := ".brera-backup-00000000000000000000000000000052.tmp"
	if err := os.Mkdir(filepath.Join(root, quarantine), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, quarantine, backup), []byte("old"), 0o600); err != nil {
		t.Fatal(err)
	}
	metadata := base64.RawURLEncoding.EncodeToString([]byte("save/data.sav"))
	if err := os.WriteFile(filepath.Join(root, quarantine, backupMarkerName(backup)), []byte(metadata), 0o600); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	s.cleanupMu.Lock()
	t.Cleanup(s.cleanupMu.Unlock)
	s.mu.Lock()
	s.cleanupDeleteQuarantineEntryLocked(quarantine, quarantine)
	s.mu.Unlock()
	entries, err := os.ReadDir(root)
	if err != nil {
		t.Fatal(err)
	}
	var recovery string
	for _, entry := range entries {
		if isRecoveryPayloadName(entry.Name()) && entry.IsDir() {
			recovery = entry.Name()
		}
	}
	if recovery == "" {
		t.Fatal("quarantine was not retained")
	}
	if got, err := os.ReadFile(filepath.Join(root, recovery, backup)); err != nil || string(got) != "old" {
		t.Fatalf("retained backup = %q, %v", got, err)
	}
}

func TestMutationPreservesAmbiguousBackupBeforeRemovingTarget(t *testing.T) {
	for _, method := range []string{http.MethodDelete, methodMove} {
		t.Run(method, func(t *testing.T) {
			s, root, backup, marker := trackedBackupFixture(t, false)
			if err := os.WriteFile(filepath.Join(root, "save", "data.sav"), []byte("published"), 0o600); err != nil {
				t.Fatal(err)
			}
			headers := map[string]string{}
			if method == methodMove {
				base := s.URL()[:strings.LastIndex(s.URL(), "/")+1]
				headers["Destination"] = base + "save/moved.sav"
				headers["Overwrite"] = "F"
			}
			status(t, do(t, s, method, "save/data.sav", nil, headers), http.StatusServiceUnavailable)
			for _, artifact := range []string{backup, marker} {
				if _, err := os.Lstat(filepath.Join(root, filepath.FromSlash(artifact))); err != nil {
					t.Fatalf("ambiguous artifact %s was removed: %v", artifact, err)
				}
			}
			if got, err := os.ReadFile(filepath.Join(root, "save", "data.sav")); err != nil || string(got) != "published" {
				t.Fatalf("target = %q, %v", got, err)
			}
		})
	}
}

func TestMutationPreservesAmbiguousRelocatedBackupBeforeRemovingTarget(t *testing.T) {
	for _, method := range []string{http.MethodDelete, methodMove} {
		t.Run(method, func(t *testing.T) {
			s, root, backup := unknownRootBackupFixture(t)
			if err := os.WriteFile(filepath.Join(root, "save", "data.sav"), []byte("published"), 0o600); err != nil {
				t.Fatal(err)
			}
			headers := map[string]string{}
			if method == methodMove {
				base := s.URL()[:strings.LastIndex(s.URL(), "/")+1]
				headers["Destination"] = base + "save/moved.sav"
				headers["Overwrite"] = "F"
			}
			status(t, do(t, s, method, "save/data.sav", nil, headers), http.StatusServiceUnavailable)
			if got, err := os.ReadFile(filepath.Join(root, filepath.FromSlash(backup))); err != nil || string(got) != "old" {
				t.Fatalf("ambiguous backup = %q, %v", got, err)
			}
			if got, err := os.ReadFile(filepath.Join(root, "save", "data.sav")); err != nil || string(got) != "published" {
				t.Fatalf("target = %q, %v", got, err)
			}
		})
	}
}

func TestRelocatedBackupIgnoresUnrelatedOldParentSymlink(t *testing.T) {
	s, root, backup := unknownRootBackupFixture(t)
	if err := os.Symlink("save", filepath.Join(root, "child")); err != nil {
		t.Skipf("symlink unavailable: %v", err)
	}
	status(t, do(t, s, http.MethodPut, "save/data.sav", strings.NewReader("new"), map[string]string{headerIfNoneMatch: "*"}), http.StatusPreconditionFailed)
	if _, err := os.Lstat(filepath.Join(root, filepath.FromSlash(backup))); !errors.Is(err, fs.ErrNotExist) {
		t.Fatalf("recovered backup remains: %v", err)
	}
	if got, err := os.ReadFile(filepath.Join(root, "save", "data.sav")); err != nil || string(got) != "old" {
		t.Fatalf("restored target = %q, %v", got, err)
	}
}

func TestBackgroundRecoveryPreservesNestedTrackedBackup(t *testing.T) {
	root := t.TempDir()
	outer := ".brera-backup-00000000000000000000000000000061.tmp"
	inner := ".brera-backup-00000000000000000000000000000062.tmp"
	if err := os.Mkdir(filepath.Join(root, outer), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(filepath.Join(root, "published"), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, outer, inner), []byte("old"), 0o600); err != nil {
		t.Fatal(err)
	}
	for name, destination := range map[string]string{
		backupMarkerName(outer):                       "published",
		filepath.Join(outer, backupMarkerName(inner)): "published/old.sav",
	} {
		metadata := base64.RawURLEncoding.EncodeToString([]byte(destination))
		if err := os.WriteFile(filepath.Join(root, name), []byte(metadata), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	s := startTestServer(t, root, Config{})
	s.cleanupMu.Lock()
	t.Cleanup(s.cleanupMu.Unlock)
	s.mu.Lock()
	s.recoverBackupMarkerLocked(context.Background(), backupMarkerName(outer))
	s.mu.Unlock()
	if got, err := os.ReadFile(filepath.Join(root, outer, inner)); err != nil || string(got) != "old" {
		t.Fatalf("nested backup = %q, %v", got, err)
	}
}

func TestDeleteRecoversMissingParentBeforeValidation(t *testing.T) {
	s, root, backup, marker := trackedBackupFixture(t, true)
	status(t, do(t, s, http.MethodDelete, "save/data.sav/old", nil, nil), http.StatusNoContent)
	for _, name := range []string{"save/data.sav/old", backup, marker} {
		if _, err := os.Lstat(filepath.Join(root, filepath.FromSlash(name))); !errors.Is(err, fs.ErrNotExist) {
			t.Fatalf("%s remains: %v", name, err)
		}
	}
	if info, err := os.Stat(filepath.Join(root, "save", "data.sav")); err != nil || !info.IsDir() {
		t.Fatalf("restored parent = %v, %v", info, err)
	}
}
