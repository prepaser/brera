package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
)

type runtimeBuildLock struct {
	PID             int    `json:"pid"`
	StartTime       string `json:"startTime"`
	HelperPID       int    `json:"helperPid,omitempty"`
	HelperStartTime string `json:"helperStartTime,omitempty"`
	Scope           string `json:"scope,omitempty"`
	Token           string `json:"token"`
}

func ownsRuntimeBuildLock(token string) bool {
	return ownsBuildLockAt(filepath.Join("build", "runtime", ".build-lock"), token)
}

func ownsBuildLockAt(path, token string) bool {
	if token == "" {
		return false
	}
	data, err := os.ReadFile(path)
	if err != nil {
		return false
	}
	owner := runtimeBuildLock{}
	if json.Unmarshal(data, &owner) != nil || owner.Token != token {
		return false
	}
	if !runtimeProcessAlive(owner.PID) {
		return false
	}
	if owner.HelperPID > 0 {
		if !runtimeProcessAlive(owner.HelperPID) {
			return false
		}
		helperStartTime := runtimeProcessStartTime(owner.HelperPID)
		if owner.HelperStartTime != "" && (helperStartTime == "" || helperStartTime != owner.HelperStartTime) {
			return false
		}
	}
	if owner.Scope != "" && runtimeProcessScope() != "" && owner.Scope != runtimeProcessScope() {
		return false
	}
	actualStartTime := runtimeProcessStartTime(owner.PID)
	if owner.StartTime == "" {
		return actualStartTime == ""
	}
	if actualStartTime == "" || actualStartTime != owner.StartTime {
		return false
	}
	return true
}

func setEnv(env []string, key, value string) []string {
	prefix := key + "="
	for index, entry := range env {
		if strings.HasPrefix(entry, prefix) {
			env[index] = prefix + value
			return env
		}
	}
	return append(env, prefix+value)
}
