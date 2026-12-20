package desktop

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/url"
	"os"
	"os/exec"
	"strings"
	"unicode/utf16"
	"unicode/utf8"
)

const (
	restartContextEnv        = "BRERA_RESTART_CONTEXT"
	maxRestartContextBytes   = 16 << 10
	maxRestartSourceName     = 200
	maxRestartSourceURL      = 4096
	maxRestartIdentity       = 1024
	restartProjectPathEnv    = "BRERA_RESTART_PROJECT_PATH"
	restartExtensionPathEnv  = "BRERA_RESTART_EXTENSION_PATH"
	restartExtensionPathsEnv = "BRERA_RESTART_EXTENSION_PATHS"
)

type RestartSource struct {
	Kind     string            `json:"kind"`
	Name     string            `json:"name,omitempty"`
	Identity string            `json:"identity,omitempty"`
	URL      string            `json:"url,omitempty"`
	Packages *[]RestartPackage `json:"packages,omitempty"`
}

type RestartPackage struct {
	Path     string `json:"path"`
	ID       string `json:"id"`
	Name     string `json:"name"`
	Priority int32  `json:"priority"`
}

type RestartContext struct {
	Project           RestartSource     `json:"project"`
	Extension         *RestartSource    `json:"extension"`
	Extensions        []RestartSource   `json:"extensions,omitempty"`
	AutomaticPackages *[]RestartPackage `json:"automaticPackages,omitempty"`
	Restarted         bool              `json:"restarted"`
	directories       []directoryRegistryEntry
}

func ConsumeRestartContext() (*RestartContext, error) {
	raw, present := os.LookupEnv(restartContextEnv)
	projectPath, projectPresent := os.LookupEnv(restartProjectPathEnv)
	extensionPath, extensionPresent := os.LookupEnv(restartExtensionPathEnv)
	extensionPaths, extensionPathsPresent := os.LookupEnv(restartExtensionPathsEnv)
	for _, name := range []string{restartContextEnv, restartProjectPathEnv, restartExtensionPathEnv, restartExtensionPathsEnv} {
		if err := os.Unsetenv(name); err != nil {
			return nil, fmt.Errorf("consume restart context: %w", err)
		}
	}
	if !present {
		return nil, nil
	}
	if raw == "" {
		return nil, errors.New("empty restart context")
	}
	context, err := decodeRestartContext(raw)
	if err != nil {
		return nil, err
	}
	for _, entry := range []struct {
		present bool
		path    string
		source  *RestartSource
	}{
		{projectPresent, projectPath, &context.Project},
		{extensionPresent, extensionPath, context.Extension},
	} {
		if !entry.present {
			continue
		}
		if entry.source == nil || entry.source.Kind != "desktop" {
			return nil, errors.New("invalid restart directory handoff")
		}
		directory := directoryRegistryEntry{Identity: entry.source.Identity, Path: entry.path}
		if !utf8.ValidString(directory.Path) || !validDirectoryRegistryEntry(directory) {
			continue
		}
		context.directories = append(context.directories, directory)
	}
	if extensionPathsPresent {
		var paths []string
		if context.Extension != nil || len(context.Extensions) == 0 || json.Unmarshal([]byte(extensionPaths), &paths) != nil || len(paths) != len(context.Extensions) {
			return nil, errors.New("invalid restart directory handoff")
		}
		for index, path := range paths {
			if path == "" {
				continue
			}
			source := context.Extensions[index]
			if source.Kind != "desktop" {
				return nil, errors.New("invalid restart directory handoff")
			}
			directory := directoryRegistryEntry{Identity: source.Identity, Path: path}
			if utf8.ValidString(path) && validDirectoryRegistryEntry(directory) {
				context.directories = append(context.directories, directory)
			}
		}
	}
	return context, nil
}

func decodeRestartContext(raw string) (*RestartContext, error) {
	if len(raw) == 0 || len(raw) > maxRestartContextBytes {
		return nil, errors.New("invalid restart context size")
	}
	decoder := json.NewDecoder(bytes.NewBufferString(raw))
	decoder.DisallowUnknownFields()
	var context RestartContext
	if err := decoder.Decode(&context); err != nil {
		return nil, fmt.Errorf("decode restart context: %w", err)
	}
	if err := decoder.Decode(new(any)); err == nil {
		return nil, errors.New("restart context contains trailing data")
	} else if !errors.Is(err, io.EOF) {
		return nil, fmt.Errorf("decode restart context: %w", err)
	}
	if !context.Restarted {
		return nil, errors.New("restart context is not marked as restarted")
	}
	if err := validateRestartSource(context.Project, true); err != nil {
		return nil, fmt.Errorf("invalid restart project: %w", err)
	}
	if err := context.validateExtensions(); err != nil {
		return nil, err
	}
	return &context, nil
}

func (context RestartContext) validateExtensions() error {
	if context.AutomaticPackages != nil {
		for _, pkg := range *context.AutomaticPackages {
			if pkg.Path == "" || pkg.ID == "" || pkg.Name == "" || hasControl(pkg.Path) || hasControl(pkg.ID) || hasControl(pkg.Name) {
				return errors.New("invalid automatic extension package")
			}
		}
	}
	if context.Extension != nil && len(context.Extensions) > 0 {
		return errors.New("restart context contains both extension forms")
	}
	if context.Extension != nil {
		if err := validateRestartSource(*context.Extension, false); err != nil {
			return fmt.Errorf("invalid restart extension: %w", err)
		}
	}
	for _, source := range context.Extensions {
		if err := validateRestartSource(source, false); err != nil {
			return fmt.Errorf("invalid restart extension: %w", err)
		}
	}
	return nil
}

func validateRestartSource(source RestartSource, project bool) error {
	if project && source.Packages != nil {
		return errors.New("packages are only valid for extensions")
	}
	if source.Packages != nil {
		for _, pkg := range *source.Packages {
			if pkg.ID == "" || pkg.Name == "" || hasControl(pkg.Path) || hasControl(pkg.ID) || hasControl(pkg.Name) {
				return errors.New("invalid restart extension package")
			}
		}
	}
	if source.Kind == "library" {
		if !project && source.Name == "Installed extensions" && source.Identity == "" && source.URL == "" {
			return nil
		}
		return errors.New("invalid installed extension library")
	}
	if source.Kind == "player" {
		if project && source.Name == "" && source.Identity == "" && source.URL == "" {
			return nil
		}
		return errors.New("player source is only valid as a project")
	}
	if source.Kind != "desktop" && source.Kind != "url" {
		return errors.New("unsupported source kind")
	}
	if source.Name == "" || len(utf16.Encode([]rune(source.Name))) > maxRestartSourceName || hasControl(source.Name) || strings.TrimSpace(source.Name) == "" {
		return errors.New("invalid source name")
	}
	switch source.Kind {
	case "desktop":
		if len(source.Identity) == 0 || len(source.Identity) > maxRestartIdentity || source.URL != "" || strings.ContainsAny(source.Identity, `/\`) || hasControl(source.Identity) {
			return errors.New("invalid desktop identity")
		}
	case "url":
		if source.Identity != "" || len(source.URL) == 0 || len(source.URL) > maxRestartSourceURL || hasControl(source.URL) {
			return errors.New("invalid source URL")
		}
		parsed, err := url.Parse(source.URL)
		if err != nil || parsed.Host == "" || parsed.Opaque != "" || (parsed.Scheme != "http" && parsed.Scheme != "https") {
			return errors.New("invalid source URL")
		}
	}
	return nil
}

func normalizeRestartSourceName(name string) string {
	name = strings.TrimSpace(name)
	var clean strings.Builder
	clean.Grow(len(name))
	for _, r := range name {
		if r < 0x20 || r == 0x7f {
			r = ' '
		}
		clean.WriteRune(r)
	}
	name = strings.TrimSpace(clean.String())
	if name == "" {
		return "project"
	}

	var bounded strings.Builder
	units := 0
	for _, r := range name {
		runeUnits := utf16.RuneLen(r)
		if units+runeUnits > maxRestartSourceName {
			break
		}
		bounded.WriteRune(r)
		units += runeUnits
	}
	name = strings.TrimSpace(bounded.String())
	if name == "" {
		return "project"
	}
	return name
}

func hasControl(value string) bool {
	for _, r := range value {
		if r < 0x20 || r == 0x7f {
			return true
		}
	}
	return false
}

func marshalRestartContext(context RestartContext) ([]byte, error) {
	context.Restarted = true
	if err := validateRestartSource(context.Project, true); err != nil {
		return nil, fmt.Errorf("invalid restart project: %w", err)
	}
	if err := context.validateExtensions(); err != nil {
		return nil, err
	}
	data, err := json.Marshal(context)
	if err != nil {
		return nil, fmt.Errorf("encode restart context: %w", err)
	}
	if len(data) > maxRestartContextBytes {
		return nil, errors.New("restart context exceeds size limit")
	}
	return data, nil
}

func restartEnvironment(environ []string, data []byte, context RestartContext) []string {
	result := make([]string, 0, len(environ)+1)
	for _, entry := range environ {
		key, _, _ := strings.Cut(entry, "=")
		if !strings.EqualFold(key, restartContextEnv) && !strings.EqualFold(key, restartProjectPathEnv) && !strings.EqualFold(key, restartExtensionPathEnv) && !strings.EqualFold(key, restartExtensionPathsEnv) {
			result = append(result, entry)
		}
	}
	result = append(result, restartContextEnv+"="+string(data))
	paths := make([]string, len(context.Extensions))
	for _, directory := range context.directories {
		if context.Project.Kind == "desktop" && directory.Identity == context.Project.Identity {
			result = append(result, restartProjectPathEnv+"="+directory.Path)
		}
		if context.Extension != nil && context.Extension.Kind == "desktop" && directory.Identity == context.Extension.Identity {
			result = append(result, restartExtensionPathEnv+"="+directory.Path)
		}
		for index, source := range context.Extensions {
			if source.Kind == "desktop" && source.Identity == directory.Identity {
				paths[index] = directory.Path
			}
		}
	}
	if len(paths) > 0 {
		encoded, _ := json.Marshal(paths)
		result = append(result, restartExtensionPathsEnv+"="+string(encoded))
	}
	return result
}

func startRestartProcess(data []byte, context RestartContext, executable string, args, environ []string, start func(*exec.Cmd) error) error {
	if executable == "" {
		return errors.New("executable path is unavailable")
	}
	cmd := exec.Command(executable, args...)
	cmd.Env = restartEnvironment(environ, data, context)
	if err := start(cmd); err != nil {
		return fmt.Errorf("start restarted process: %w", err)
	}
	if cmd.Process != nil {
		_ = cmd.Process.Release()
	}
	return nil
}

func relaunch(data []byte, context RestartContext) error {
	executable, err := os.Executable()
	if err != nil {
		return fmt.Errorf("locate executable for restart: %w", err)
	}
	return startRestartProcess(data, context, executable, os.Args[1:], os.Environ(), func(cmd *exec.Cmd) error {
		return cmd.Start()
	})
}
