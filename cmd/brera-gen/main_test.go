package main

import (
	"bytes"
	"compress/gzip"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"html/template"
	"io"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
)

func TestMain(m *testing.M) {
	if err := os.Chdir(filepath.Join("..", "..")); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	os.Exit(m.Run())
}

func TestEmbedFontRequiresReference(t *testing.T) {
	if _, err := embedFonts([]byte("body{}"), "missing"); err == nil {
		t.Fatal("expected missing font reference error")
	}
}

func TestEmbedFonts(t *testing.T) {
	dir := t.TempDir()
	for _, name := range []string{"core", "ko"} {
		if err := os.WriteFile(filepath.Join(dir, "brera-era-mono-"+name+".woff2"), []byte(name), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	css, err := embedFonts([]byte(`url("./fonts/brera-era-mono-core.woff2") url("./fonts/brera-era-mono-ko.woff2")`), dir)
	if err != nil || string(css) != `url("data:font/woff2;base64,Y29yZQ==") url("data:font/woff2;base64,a28=")` {
		t.Fatalf("embedding fonts: %s, %v", css, err)
	}
}

func TestLoadRuntimeBundleEmbedsWorker(t *testing.T) {
	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "worker.js"), []byte(`self.postMessage("</ScRiPt>")`), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "ui.js"), []byte("globalThis.ui=\"</sCrIpT>\";\nglobalThis.ready=true"), 0o644); err != nil {
		t.Fatal(err)
	}
	js, err := loadRuntimeBundle(dir)
	if err != nil {
		t.Fatal(err)
	}
	text := string(js)
	if !strings.Contains(text, `__BRERA_WORKER_SOURCE__`) || !strings.Contains(text, `globalThis.ready=true`) {
		t.Fatalf("runtime assets were not embedded: %s", text)
	}
	if strings.Contains(strings.ToLower(text), "</script") {
		t.Fatalf("runtime bundle can close its script element: %s", text)
	}
	if !strings.Contains(text, `globalThis.ui="\x3c/sCrIpT>"`) {
		t.Fatalf("UI script end tag was not escaped: %s", text)
	}
	if !strings.Contains(text, `self.postMessage(\"\u003c/ScRiPt\u003e\")`) {
		t.Fatalf("worker JSON changed unexpectedly: %s", text)
	}
}

func TestLoadWasmAssetValidatesHeaderAndSize(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "brera_wasm.opt.wasm")
	valid := []byte{0x00, 'a', 's', 'm', 0x01, 0x00, 0x00, 0x00, 0x00}
	if err := os.WriteFile(path, valid, 0o644); err != nil {
		t.Fatal(err)
	}
	got, err := loadWasmAsset(path)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(got, valid) {
		t.Fatalf("WASM bytes changed: %x", got)
	}

	if err := os.WriteFile(path, []byte("not wasm"), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := loadWasmAsset(path); err == nil {
		t.Fatal("accepted an invalid WASM header")
	}
	if _, err := loadWasmAsset(filepath.Join(dir, "missing.wasm")); err == nil {
		t.Fatal("accepted a missing WASM asset")
	}
	if err := os.Truncate(path, maxWasmAssetBytes+1); err != nil {
		t.Fatal(err)
	}
	if _, err := loadWasmAsset(path); err == nil {
		t.Fatal("accepted an oversized WASM asset")
	}
}

func TestLoadRuntimeWasmUsesFinalBindgenArtifact(t *testing.T) {
	dir := t.TempDir()
	if err := os.Mkdir(filepath.Join(dir, "wasm"), 0o755); err != nil {
		t.Fatal(err)
	}
	intermediate := []byte{0x00, 'a', 's', 'm', 0x01, 0x00, 0x00, 0x00, 'i'}
	final := []byte{0x00, 'a', 's', 'm', 0x01, 0x00, 0x00, 0x00, 'f'}
	if err := os.WriteFile(filepath.Join(dir, "brera_wasm.opt.wasm"), intermediate, 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "wasm", "brera_wasm.wasm"), final, 0o644); err != nil {
		t.Fatal(err)
	}
	encoded, err := loadRuntimeWasmBase64(dir)
	if err != nil {
		t.Fatal(err)
	}
	decoded, err := base64.StdEncoding.DecodeString(encoded)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.HasPrefix(decoded, []byte{0x1f, 0x8b}) {
		t.Fatalf("embedded WASM is not gzip-compressed: %x", decoded[:min(len(decoded), 8)])
	}
	reader, err := gzip.NewReader(bytes.NewReader(decoded))
	if err != nil {
		t.Fatal(err)
	}
	finalPayload, err := io.ReadAll(reader)
	if err != nil {
		t.Fatal(err)
	}
	if err := reader.Close(); err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(finalPayload, final) {
		t.Fatalf("embedded WASM was not the final bindgen artifact: %x", finalPayload)
	}
	encodedAgain, err := loadRuntimeWasmBase64(dir)
	if err != nil {
		t.Fatal(err)
	}
	if encodedAgain != encoded {
		t.Fatal("embedded WASM gzip output is not deterministic")
	}

	if err := os.Remove(filepath.Join(dir, "wasm", "brera_wasm.wasm")); err != nil {
		t.Fatal(err)
	}
	if _, err := loadRuntimeWasmBase64(dir); err == nil {
		t.Fatal("accepted a missing final bindgen artifact")
	}
}

func TestRuntimeTemplateEmitsInertWasmAsset(t *testing.T) {
	templateBytes, err := os.ReadFile(filepath.Join("runtime", "index.html"))
	if err != nil {
		t.Fatal(err)
	}
	tmpl, err := template.New("runtime").Parse(string(templateBytes))
	if err != nil {
		t.Fatal(err)
	}
	const payload = "AGFzbQEAAAAA"
	var output bytes.Buffer
	if err := tmpl.Execute(&output, pageData{
		BuildTime: "test",
		CSS:       template.CSS("body{}"),
		JS:        template.JS("globalThis.ready=true"),
		WASM:      template.HTML(payload),
	}); err != nil {
		t.Fatal(err)
	}
	text := output.String()
	needle := `<script id="brera-wasm" type="application/octet-stream">` + payload + `</script>`
	if !strings.Contains(text, needle) {
		t.Fatalf("WASM asset was not emitted as an inert payload: %s", text)
	}
	bootstrap := strings.Index(text, "globalThis.ready=true")
	if bootstrap < strings.Index(text, needle)+len(needle) {
		t.Fatal("WASM asset was emitted after executable JavaScript")
	}
	if err := validateRuntimeTemplate(output.Bytes(), payload, "globalThis.ready=true"); err != nil {
		t.Fatal(err)
	}
}

func TestRuntimeTemplateRequiresRenderedWasmAsset(t *testing.T) {
	const payload = "AGFzbQEAAAAA"
	const asset = `<script id="brera-wasm" type="application/octet-stream">` + payload + `</script>`
	const runtime = "globalThis.ready=true"
	for name, markup := range map[string]string{
		"missing":       "<html><body>custom</body></html>",
		"comment":       "<!-- .WASM " + asset + " -->",
		"template":      "<template>" + asset + "</template>",
		"noscript":      "<noscript>" + asset + "</noscript>",
		"textarea":      "<textarea>" + asset + "</textarea>",
		"wrong element": strings.ReplaceAll(asset, "script", "div"),
		"wrong type":    strings.ReplaceAll(asset, "application/octet-stream", "text/plain"),
		"wrong ID":      strings.ReplaceAll(asset, "brera-wasm", "wasm"),
		"duplicate":     asset + asset,
		"shadowed ID":   `<div id="brera-wasm"></div>` + asset,
		"wrong payload": strings.ReplaceAll(asset, payload, "AGFzbQEAAAA="),
		"unrendered":    strings.ReplaceAll(asset, payload, "{{ .WASM }}"),
		"empty":         strings.ReplaceAll(asset, payload, ""),
		"svg":           "<svg>" + asset + "</svg>",
	} {
		t.Run(name, func(t *testing.T) {
			if err := validateRuntimeTemplate([]byte(markup+"<script>"+runtime+"</script>"), payload, runtime); err == nil {
				t.Fatal("accepted missing or invalid WASM asset")
			}
		})
	}
	for _, markup := range []string{asset, "<template>" + asset + "</template>" + asset, `<SCRIPT TYPE='application/octet-stream' ID='brera-wasm'>` + payload + `</SCRIPT>`, strings.ReplaceAll(asset, payload, "\n "+payload+"\n")} {
		if err := validateRuntimeTemplate([]byte(markup+"<script>"+runtime+"</script>"), payload, runtime); err != nil {
			t.Fatal(err)
		}
	}
}

func TestRuntimeTemplateRequiresExecutableRuntimeScript(t *testing.T) {
	const wasm = "AGFzbQEAAAAA"
	const asset = `<script id="brera-wasm" type="application/octet-stream">` + wasm + `</script>`
	const runtime = "globalThis.ready=true"
	for name, script := range map[string]string{
		"missing":        "",
		"template":       "<template><script>" + runtime + "</script></template>",
		"nested":         "<template><template><script>" + runtime + "</script></template></template>",
		"comment":        "<!-- <script>" + runtime + "</script> -->",
		"noscript":       "<noscript><script>" + runtime + "</script></noscript>",
		"textarea":       "<textarea><script>" + runtime + "</script></textarea>",
		"svg":            "<svg><script>" + runtime + "</script></svg>",
		"data":           `<script type="text/plain">` + runtime + `</script>`,
		"MIME parameter": `<script type="text/javascript; charset=utf-8">` + runtime + `</script>`,
		"padded module":  `<script type=" module ">` + runtime + `</script>`,
		"blank type":     `<script type=" ">` + runtime + `</script>`,
		"import map":     `<script type="importmap">` + runtime + `</script>`,
		"source":         `<script src="external.js">` + runtime + `</script>`,
		"empty source":   `<script src>` + runtime + `</script>`,
		"nomodule":       `<script nomodule>` + runtime + `</script>`,
		"inert event":    `<script for="button" event="onclick">` + runtime + `</script>`,
		"wrong language": `<script language="vbscript">` + runtime + `</script>`,
		"wrong payload":  `<script>globalThis.ready=false</script>`,
	} {
		t.Run(name, func(t *testing.T) {
			if err := validateRuntimeTemplate([]byte(asset+script), wasm, runtime); err == nil {
				t.Fatal("accepted missing or inactive runtime script")
			}
		})
	}
	for name, script := range map[string]string{
		"classic":         "<script>\n" + runtime + "\n</script>",
		"module":          `<script type="module">` + runtime + `</script>`,
		"module nomodule": `<script type="module" nomodule>` + runtime + `</script>`,
		"MIME":            `<script type=" Application/JavaScript ">` + runtime + `</script>`,
		"language":        `<script language="javascript">` + runtime + `</script>`,
		"wrapped":         "<script>if (true) { " + runtime + " }</script>",
	} {
		t.Run(name, func(t *testing.T) {
			if err := validateRuntimeTemplate([]byte(asset+script), wasm, runtime); err != nil {
				t.Fatal(err)
			}
		})
	}
}

func TestEscapeScriptEndTagsLeavesOrdinaryJavaScriptUntouched(t *testing.T) {
	input := []byte(`globalThis.value = "<script>";`)
	if got := string(escapeScriptEndTags(input)); got != string(input) {
		t.Fatalf("ordinary JavaScript changed: %s", got)
	}
}

func TestEscapeStyleEndTagsPreservesHTMLRawTextBoundary(t *testing.T) {
	input := []byte(`x::before{content:"</StYlE><p id=broken>broken</p>"}`)
	got := string(escapeStyleEndTags(input))
	if strings.Contains(strings.ToLower(got), "</style") {
		t.Fatalf("CSS can close its style element: %s", got)
	}
	if !strings.Contains(got, `\3c /StYlE>`) {
		t.Fatalf("CSS end tag did not use a CSS escape: %s", got)
	}
	html := "<style>" + got + "</style>"
	if strings.Count(strings.ToLower(html), "</style") != 1 {
		t.Fatalf("generated HTML contains an extra style boundary: %s", html)
	}
	ordinary := []byte(`body{color:white}`)
	if escaped := escapeStyleEndTags(ordinary); string(escaped) != string(ordinary) {
		t.Fatalf("ordinary CSS changed: %s", escaped)
	}
}

func TestEnableLauncherModePrependsStartupFlag(t *testing.T) {
	got := string(enableLauncherMode([]byte("globalThis.ready=true")))
	if got != "globalThis.__BRERA_LAUNCHER__=true;\nglobalThis.ready=true" {
		t.Fatalf("unexpected launcher runtime: %s", got)
	}
}

func TestAtomicOutputPreservesPreviousFileWhenPublicationFails(t *testing.T) {
	directory := t.TempDir()
	output := filepath.Join(directory, "brera.html")
	if err := os.WriteFile(output, []byte("previous"), 0o644); err != nil {
		t.Fatal(err)
	}
	expected := errors.New("publication failed")
	err := writeOutputAtomically(output, []byte("replacement"), func(string, string) error { return expected })
	if !errors.Is(err, expected) {
		t.Fatalf("unexpected publication error: %v", err)
	}
	data, err := os.ReadFile(output)
	if err != nil {
		t.Fatal(err)
	}
	if string(data) != "previous" {
		t.Fatalf("failed publication changed output: %q", data)
	}
	entries, err := os.ReadDir(directory)
	if err != nil {
		t.Fatal(err)
	}
	if len(entries) != 1 || entries[0].Name() != "brera.html" {
		t.Fatalf("atomic output leaked temporary files: %v", entries)
	}
}

func TestAtomicOutputReplacesExistingFile(t *testing.T) {
	directory := t.TempDir()
	output := filepath.Join(directory, "brera.html")
	if err := os.WriteFile(output, []byte("previous"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := writeOutputAtomically(output, []byte("replacement"), replaceGeneratedOutput); err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(output)
	if err != nil {
		t.Fatal(err)
	}
	if string(data) != "replacement" {
		t.Fatalf("atomic publication retained old output: %q", data)
	}
}

func TestAtomicOutputReclaimsOwnedDeadTemporary(t *testing.T) {
	directory := t.TempDir()
	output := filepath.Join(directory, "brera.html")
	prefix, err := generatedOutputTempPrefix(output)
	if err != nil {
		t.Fatal(err)
	}
	dead := filepath.Join(directory, prefix+"999999999-dead-owner-partial")
	unowned := filepath.Join(directory, ".brera-output-unowned")
	if err := os.WriteFile(dead, []byte("partial"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(unowned, []byte("keep"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := writeOutputAtomically(output, []byte("replacement"), replaceGeneratedOutput); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(dead); !os.IsNotExist(err) {
		t.Fatalf("owned dead temporary was not reclaimed: %v", err)
	}
	if data, err := os.ReadFile(unowned); err != nil || string(data) != "keep" {
		t.Fatalf("unowned temporary changed: %q, %v", data, err)
	}
}

func TestRejectGeneratedOutputAlias(t *testing.T) {
	directory := t.TempDir()
	t.Chdir(directory)
	t.Setenv("CARGO_TARGET_DIR", "")
	src := filepath.Join(directory, "runtime")
	runtimeDir := filepath.Join(directory, "build", "runtime")
	assertAlias := func(path string) {
		t.Helper()
		if err := rejectGeneratedOutputAlias(src, path); err == nil {
			t.Fatalf("accepted protected output path: %s", path)
		}
	}
	for _, path := range []string{
		filepath.Join(src, "index.html"),
		filepath.Join(src, "style.css"),
		filepath.Join(src, "fonts", "brera-era-mono.woff2"),
		filepath.Join(src, "fonts", "brera-era-mono-core.woff2"),
		filepath.Join(runtimeDir, "worker.js"),
		filepath.Join(runtimeDir, "ui.js"),
		filepath.Join(runtimeDir, "brera_wasm.opt.wasm"),
		filepath.Join(runtimeDir, "wasm-opt-cache.json"),
		filepath.Join(runtimeDir, ".build-lock"),
		filepath.Join(runtimeDir, ".build-lock.guard"),
		filepath.Join(runtimeDir, ".runtime-publish-transaction.json"),
	} {
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte("input"), 0o644); err != nil {
			t.Fatal(err)
		}
		assertAlias(path)
	}
	if err := os.Mkdir(filepath.Join(runtimeDir, "wasm"), 0o755); err != nil {
		t.Fatal(err)
	}
	assertAlias(filepath.Join(runtimeDir, "wasm"))
	wasmArtifact := filepath.Join(runtimeDir, "wasm", "brera_wasm.wasm")
	if err := os.WriteFile(wasmArtifact, []byte("wasm"), 0o644); err != nil {
		t.Fatal(err)
	}
	assertAlias(wasmArtifact)

	cargoRelease := func(target string) string {
		return filepath.Join(target, "wasm32-unknown-unknown", "release", "brera_wasm.wasm")
	}
	assertAlias(cargoRelease(filepath.Join(directory, "target")))
	t.Setenv("CARGO_TARGET_DIR", "relative-target")
	assertAlias(cargoRelease(filepath.Join(directory, "relative-target")))
	absoluteTarget := filepath.Join(directory, "absolute-target")
	t.Setenv("CARGO_TARGET_DIR", absoluteTarget)
	assertAlias(cargoRelease(absoluteTarget))
	actualTarget := filepath.Join(directory, "actual-target")
	linkedTarget := filepath.Join(directory, "linked-target")
	if err := os.Mkdir(actualTarget, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(actualTarget, linkedTarget); err != nil {
		if runtime.GOOS == "windows" {
			t.Skipf("create symlink: %v", err)
		}
		t.Fatal(err)
	}
	t.Setenv("CARGO_TARGET_DIR", linkedTarget)
	assertAlias(cargoRelease(actualTarget))

	linkedRuntime := filepath.Join(directory, "linked-runtime")
	if err := os.Symlink(runtimeDir, linkedRuntime); err != nil {
		if runtime.GOOS == "windows" {
			t.Skipf("create symlink: %v", err)
		}
		t.Fatal(err)
	}
	if err := rejectGeneratedOutputAlias(src, filepath.Join(linkedRuntime, "worker.js")); err == nil {
		t.Fatal("accepted symlinked runtime alias as output")
	}
	if err := rejectGeneratedOutputAlias(src, filepath.Join(directory, "brera.html")); err != nil {
		t.Fatalf("rejected unrelated output: %v", err)
	}
}

func TestSameRuntimeBuildLockPathRequiresExplicitPath(t *testing.T) {
	t.Chdir(t.TempDir())
	if sameRuntimeBuildLockPath("") {
		t.Fatal("accepted an unspecified inherited lock path")
	}
	if !sameRuntimeBuildLockPath(filepath.Join("build", "runtime", ".build-lock")) {
		t.Fatal("rejected the runtime lock path")
	}
	absolute, err := filepath.Abs(filepath.Join("build", "runtime", ".build-lock"))
	if err != nil {
		t.Fatal(err)
	}
	if !sameRuntimeBuildLockPath(absolute) {
		t.Fatal("rejected the absolute runtime lock path")
	}
	if sameRuntimeBuildLockPath(filepath.Join("build", "desktop", ".build-lock")) {
		t.Fatal("accepted a desktop lock path as the runtime lock")
	}
	runtimeDir := filepath.Join("build", "runtime")
	if err := os.MkdirAll(runtimeDir, 0o755); err != nil {
		t.Fatal(err)
	}
	lockPath := filepath.Join(runtimeDir, ".build-lock")
	if err := os.WriteFile(lockPath, []byte("lock"), 0o600); err != nil {
		t.Fatal(err)
	}
	hardlinkAlias := filepath.Join(t.TempDir(), "runtime-build-lock-hardlink")
	if err := os.Link(lockPath, hardlinkAlias); err == nil {
		if !sameRuntimeBuildLockPath(hardlinkAlias) {
			t.Fatal("rejected a hardlink alias of the runtime lock path")
		}
	} else if runtime.GOOS != "windows" {
		t.Fatal(err)
	}
	if sameRuntimeBuildLockPath(filepath.Join(lockPath, "nested")) {
		t.Fatal("accepted a nested lock path as the runtime lock")
	}
	aliasRoot := filepath.Join(t.TempDir(), "project-alias")
	projectRoot, err := os.Getwd()
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(projectRoot, aliasRoot); err == nil {
		if !sameRuntimeBuildLockPath(filepath.Join(aliasRoot, "build", "runtime", ".build-lock")) {
			t.Fatal("rejected a symlink alias of the runtime lock path")
		}
	} else if runtime.GOOS != "windows" {
		t.Fatal(err)
	}
	if runtime.GOOS == "windows" && !sameRuntimeBuildLockPath(strings.ToUpper(lockPath)) {
		t.Fatal("rejected a case variant of the runtime lock path")
	}
}

func TestOwnsBuildLockAtValidatesInheritedOwner(t *testing.T) {
	directory := t.TempDir()
	path := filepath.Join(directory, ".build-lock")
	startTime := runtimeProcessStartTime(os.Getpid())
	if startTime == "" {
		t.Skip("process start identity is unavailable")
	}
	token := "outer-token"
	owner, err := json.Marshal(runtimeBuildLock{PID: os.Getpid(), StartTime: startTime, Scope: runtimeProcessScope(), Token: token})
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, append(owner, '\n'), 0o600); err != nil {
		t.Fatal(err)
	}
	if !ownsBuildLockAt(path, token) {
		t.Fatal("rejected a live inherited owner")
	}
	if ownsBuildLockAt(path, "wrong-token") {
		t.Fatal("accepted an inherited owner with a different token")
	}
	if ownsBuildLockAt(filepath.Join(directory, "missing"), token) {
		t.Fatal("accepted a missing inherited lock")
	}
}

func TestRuntimeProcessStartIdentity(t *testing.T) {
	if runtime.GOOS != "linux" && runtime.GOOS != "darwin" && runtime.GOOS != "windows" {
		t.Skip("process start identity is platform-specific")
	}
	if runtimeProcessStartTime(os.Getpid()) == "" {
		t.Fatal("current process has no start identity")
	}
}

func TestRunRequiresSupervisor(t *testing.T) {
	err := run("runtime", filepath.Join(t.TempDir(), "out.html"), "test", false, false, "")
	if err == nil || !strings.Contains(err.Error(), "runtime build lock ownership lost") {
		t.Fatalf("run without supervisor returned %v", err)
	}
}
