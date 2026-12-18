package launcher

import (
	"encoding/hex"
	"errors"
	"net/http"
	"os"
	"path"
	"strings"
)

func (s *Server) authorizeRequest(w http.ResponseWriter, r *http.Request) (string, bool) {
	if r.Host != s.host {
		http.Error(w, "invalid Host", http.StatusMisdirectedRequest)
		return "", false
	}
	if !strings.HasPrefix(r.URL.Path, s.base) {
		http.NotFound(w, r)
		return "", false
	}
	if !s.allowOrigin(w, r) {
		return "", false
	}
	rel, err := requestPath(strings.TrimPrefix(r.URL.Path, s.base))
	if err != nil {
		http.Error(w, "invalid path", http.StatusBadRequest)
		return "", false
	}
	if s.staticOnly && rel != playerPage && rel != sessionPage {
		http.NotFound(w, r)
		return "", false
	}
	return rel, true
}

func (s *Server) allowOrigin(w http.ResponseWriter, r *http.Request) bool {
	origin := r.Header.Get("Origin")
	if origin == "" {
		return true
	}
	allowedOrigin := s.allowedOrigin
	if allowedOrigin == "" {
		allowedOrigin = "http://" + s.host
	}
	if origin != allowedOrigin {
		http.Error(w, "invalid Origin", http.StatusForbidden)
		return false
	}
	w.Header().Set("Access-Control-Allow-Origin", allowedOrigin)
	w.Header().Set("Access-Control-Expose-Headers", corsExposeHeaders)
	w.Header().Set("Vary", "Origin")
	return true
}

func requestPath(value string) (string, error) {
	if len(value) > maxDAVPathSize {
		return "", errors.New("path too long")
	}
	if value == "" || value == "/" {
		return ".", nil
	}
	value = strings.TrimSuffix(value, "/")
	if value == "" {
		return ".", nil
	}
	if strings.Contains(value, "\\") {
		return "", errors.New("backslash path")
	}
	for _, part := range strings.Split(value, "/") {
		if part == "" || part == "." || part == ".." {
			return "", errors.New("non-canonical path")
		}
	}
	return value, nil
}

func (s *Server) isReserved(rel string) bool {
	if rel == "." {
		return false
	}
	if !strings.Contains(rel, "/") {
		if _, ok := s.reserved[asciiFold(rel)]; ok {
			return true
		}
		for _, name := range s.reservedNames {
			if strings.EqualFold(name, rel) {
				return true
			}
		}
	}
	if s.root == nil {
		return false
	}
	info, err := s.root.Stat(rel)
	if err != nil {
		return false
	}
	for _, name := range s.reservedNames {
		reserved, err := s.root.Stat(name)
		if err == nil && os.SameFile(info, reserved) {
			return true
		}
	}
	return false
}

func isPrivatePath(rel string) bool {
	for _, part := range strings.Split(rel, "/") {
		if isPrivateNamespaceName(part) {
			return true
		}
	}
	return false
}

func isPrivateNamespaceName(name string) bool {
	return asciiFold(name) == ".brera-generator" || isPrivateArtifactName(name) || isDeleteQuarantineName(name) || isRetainedDeleteName(name) || isBackupName(name) || isDeleteLeaseName(name)
}

func isPrivateArtifactName(name string) bool {
	return isPutTempName(name) || isOwnedDeleteQuarantineName(name) || isBackupMarkerName(name) || isLeaseArtifactName(name) || isLeaseBackupName(name)
}

func isPutTempName(name string) bool {
	return hasHexNonce(name, ".brera-put-", ".tmp")
}

func isDeleteQuarantineName(name string) bool {
	name = asciiFold(name)
	return strings.HasPrefix(name, ".brera-delete-") && strings.HasSuffix(name, ".tmp")
}

func isOwnedDeleteQuarantineName(name string) bool {
	return hasHexNonce(name, ".brera-delete-", ".tmp")
}

func isBackupName(name string) bool {
	name = asciiFold(name)
	return strings.HasPrefix(name, ".brera-backup-") && strings.HasSuffix(name, ".tmp")
}

func isBackupMarkerName(name string) bool {
	return hasHexNonce(name, ".brera-backup-", ".tmp.meta")
}

func isRetainedDeleteName(name string) bool {
	name = asciiFold(name)
	return strings.HasPrefix(name, ".brera-retained-") && strings.HasSuffix(name, ".tmp")
}

func isDeleteLeaseName(name string) bool {
	name = asciiFold(name)
	return strings.HasPrefix(name, ".brera-delete-") && strings.HasSuffix(name, ".tmp.lease")
}

func isLeaseArtifactName(name string) bool {
	return hasHexNonce(name, ".brera-lease-temp-", ".tmp")
}

func isLeaseBackupName(name string) bool {
	return hasHexNonce(name, ".brera-delete-", ".tmp.lease.backup")
}

func hasHexNonce(name, prefix, suffix string) bool {
	name = asciiFold(name)
	if !strings.HasPrefix(name, prefix) || !strings.HasSuffix(name, suffix) {
		return false
	}
	nonce := strings.TrimSuffix(strings.TrimPrefix(name, prefix), suffix)
	return validHexNonce(nonce)
}

func validHexNonce(value string) bool {
	if len(value) != 32 {
		return false
	}
	_, err := hex.DecodeString(value)
	return err == nil
}

func isRecoveryPayloadName(name string) bool {
	name = asciiFold(name)
	return strings.HasPrefix(name, "brera_recovery_") && !strings.HasSuffix(name, ".meta")
}

func isRecoveryMetadataName(name string) bool {
	name = asciiFold(name)
	return strings.HasPrefix(name, "brera_recovery_") && strings.HasSuffix(name, ".meta")
}

func isRecoveryPayload(rel string) bool { return isRecoveryPayloadName(path.Base(rel)) }

func isRecoveryMetadata(rel string) bool { return isRecoveryMetadataName(path.Base(rel)) }

func isRecoveryNamespace(rel string) bool {
	return isRecoveryPayload(rel) || isRecoveryMetadata(rel)
}

func isVirtualPath(rel string) bool {
	rel = asciiFold(rel)
	return rel == playerPage || rel == sessionPage
}

func (s *Server) isUnavailableDAVPath(rel string) bool {
	return isVirtualPath(rel) || s.isReserved(rel) || isPrivatePath(rel)
}

func asciiFold(value string) string {
	b := []byte(value)
	for i, c := range b {
		if c >= 'A' && c <= 'Z' {
			b[i] = c + ('a' - 'A')
		}
	}
	return string(b)
}
