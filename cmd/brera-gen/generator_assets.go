package main

import (
	"bytes"
	"compress/gzip"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"strings"

	"golang.org/x/net/html"
)

const maxWasmAssetBytes = 64 << 20

var wasmHeader = [...]byte{0x00, 'a', 's', 'm', 0x01, 0x00, 0x00, 0x00}

func loadPageAssets(src string) ([]byte, []byte, error) {
	htmlBytes, err := readAsset(filepath.Join(src, "index.html"))
	if err != nil {
		return nil, nil, err
	}
	cssBytes, err := readAsset(filepath.Join(src, "style.css"))
	if err != nil {
		return nil, nil, err
	}
	cssBytes, err = embedFonts(cssBytes, filepath.Join(src, "fonts"))
	return htmlBytes, cssBytes, err
}

var fontReference = regexp.MustCompile(`\./fonts/(brera-era-mono(?:-[a-z0-9]+)?\.woff2)`)

func embedFonts(css []byte, dir string) ([]byte, error) {
	refs := fontReference.FindAllSubmatchIndex(css, -1)
	if len(refs) == 0 {
		return nil, fmt.Errorf("font reference not found in CSS")
	}
	var result []byte
	offset := 0
	for _, ref := range refs {
		font, err := readAsset(filepath.Join(dir, string(css[ref[2]:ref[3]])))
		if err != nil {
			return nil, err
		}
		result = append(result, css[offset:ref[0]]...)
		result = append(result, "data:font/woff2;base64,"...)
		result = base64.StdEncoding.AppendEncode(result, font)
		offset = ref[1]
	}
	return append(result, css[offset:]...), nil
}

func readAsset(path string) ([]byte, error) {
	data, err := os.ReadFile(path)
	if err != nil {
		return nil, fmt.Errorf("read %s: %w", path, err)
	}
	return data, nil
}

func optimizeAssets(js, css []byte, minify bool) ([]byte, []byte, error) {
	if !minify {
		return js, css, nil
	}
	css, err := minifyAsset("css", css)
	if err != nil {
		return nil, nil, err
	}
	js, err = minifyAsset("js", js)
	return js, css, err
}

func loadRuntimeBundle(dir string) ([]byte, error) {
	worker, err := os.ReadFile(filepath.Join(dir, "worker.js"))
	if err != nil {
		return nil, fmt.Errorf("read worker: %w", err)
	}
	ui, err := os.ReadFile(filepath.Join(dir, "ui.js"))
	if err != nil {
		return nil, fmt.Errorf("read UI: %w", err)
	}
	workerLiteral, err := json.Marshal(string(worker))
	if err != nil {
		return nil, fmt.Errorf("encode worker: %w", err)
	}
	var out bytes.Buffer
	out.WriteString("globalThis.__BRERA_WORKER_SOURCE__=")
	out.Write(workerLiteral)
	out.WriteString(";\n")
	out.Write(ui)
	return escapeScriptEndTags(out.Bytes()), nil
}

func loadWasmAsset(path string) ([]byte, error) {
	file, err := os.Open(path)
	if err != nil {
		return nil, fmt.Errorf("open WASM: %w", err)
	}
	defer file.Close()
	info, err := file.Stat()
	if err != nil {
		return nil, fmt.Errorf("stat WASM: %w", err)
	}
	if !info.Mode().IsRegular() {
		return nil, fmt.Errorf("WASM asset is not a regular file: %s", path)
	}
	if info.Size() <= 0 {
		return nil, fmt.Errorf("WASM asset is empty: %s", path)
	}
	if info.Size() > maxWasmAssetBytes {
		return nil, fmt.Errorf("WASM asset exceeds %d bytes: %s", maxWasmAssetBytes, path)
	}
	data, err := io.ReadAll(io.LimitReader(file, maxWasmAssetBytes+1))
	if err != nil {
		return nil, fmt.Errorf("read WASM: %w", err)
	}
	if len(data) > maxWasmAssetBytes || int64(len(data)) != info.Size() {
		return nil, fmt.Errorf("WASM asset changed while reading: %s", path)
	}
	if len(data) < len(wasmHeader) || !bytes.Equal(data[:len(wasmHeader)], wasmHeader[:]) {
		return nil, fmt.Errorf("invalid WASM asset: %s", path)
	}
	return data, nil
}

func loadRuntimeWasmBase64(runtimeDir string) (string, error) {
	data, err := loadWasmAsset(filepath.Join(runtimeDir, "wasm", "brera_wasm.wasm"))
	if err != nil {
		return "", err
	}
	var compressed bytes.Buffer
	writer, err := gzip.NewWriterLevel(&compressed, gzip.BestCompression)
	if err != nil {
		return "", fmt.Errorf("create compressed WASM asset: %w", err)
	}
	if _, err := writer.Write(data); err != nil {
		return "", fmt.Errorf("compress WASM asset: %w", err)
	}
	if err := writer.Close(); err != nil {
		return "", fmt.Errorf("finish compressed WASM asset: %w", err)
	}
	return base64.StdEncoding.EncodeToString(compressed.Bytes()), nil
}

func validateRuntimeTemplate(htmlBytes []byte, wasmBase64, runtimeJS string) error {
	doc, err := html.Parse(bytes.NewReader(htmlBytes))
	if err != nil {
		return fmt.Errorf("parse rendered runtime HTML: %w", err)
	}
	if err := validateWasmTemplate(doc, wasmBase64); err != nil {
		return err
	}
	for node := range doc.Descendants() {
		if node.Type != html.ElementNode || node.Namespace != "" || node.Data != "script" || inHTMLTemplate(node) || !executableScript(node) {
			continue
		}
		if node.FirstChild != nil && node.FirstChild.Type == html.TextNode && node.FirstChild.NextSibling == nil && strings.Contains(node.FirstChild.Data, runtimeJS) {
			return nil
		}
	}
	return fmt.Errorf("runtime HTML must contain the rendered .JS payload in an executable inline script")
}

func validateWasmTemplate(doc *html.Node, wasmBase64 string) error {
	var asset *html.Node
	for node := range doc.Descendants() {
		if node.Type != html.ElementNode || htmlAttribute(node, "id") != "brera-wasm" {
			continue
		}
		if inHTMLTemplate(node) {
			continue
		}
		if asset != nil {
			return fmt.Errorf("runtime HTML contains duplicate brera-wasm IDs")
		}
		asset = node
	}
	if asset == nil || asset.Namespace != "" || asset.Data != "script" || htmlAttribute(asset, "type") != "application/octet-stream" {
		return fmt.Errorf("runtime HTML must contain a script with id=brera-wasm and type=application/octet-stream")
	}
	if asset.FirstChild == nil || asset.FirstChild.Type != html.TextNode || asset.FirstChild.NextSibling != nil || strings.TrimSpace(asset.FirstChild.Data) != wasmBase64 {
		return fmt.Errorf("runtime HTML brera-wasm script must contain the rendered .WASM payload")
	}
	return nil
}

func inHTMLTemplate(node *html.Node) bool {
	for parent := range node.Ancestors() {
		if parent.Namespace == "" && parent.Data == "template" {
			return true
		}
	}
	return false
}

func executableScript(node *html.Node) bool {
	var scriptType, language string
	var scriptEvent, scriptFor *string
	var hasType, noModule bool
	const asciiWhitespace = "\t\n\f\r "
	for _, attr := range node.Attr {
		if attr.Namespace != "" {
			continue
		}
		switch attr.Key {
		case "src":
			return false
		case "nomodule":
			noModule = true
		case "type":
			hasType = true
			scriptType = attr.Val
		case "language":
			language = attr.Val
		case "event":
			scriptEvent = &attr.Val
		case "for":
			scriptFor = &attr.Val
		}
	}
	if !hasType && language != "" {
		scriptType = "text/" + language
	}
	if strings.EqualFold(scriptType, "module") {
		return true
	}
	if noModule {
		return false
	}
	if scriptEvent != nil && scriptFor != nil {
		event := strings.ToLower(strings.Trim(*scriptEvent, asciiWhitespace))
		if !strings.EqualFold(strings.Trim(*scriptFor, asciiWhitespace), "window") || (event != "onload" && event != "onload()") {
			return false
		}
	}
	if scriptType == "" {
		return true
	}
	if hasType {
		scriptType = strings.Trim(scriptType, asciiWhitespace)
	}
	switch strings.ToLower(scriptType) {
	case "application/ecmascript", "application/javascript", "application/x-ecmascript", "application/x-javascript",
		"text/ecmascript", "text/javascript", "text/javascript1.0", "text/javascript1.1", "text/javascript1.2",
		"text/javascript1.3", "text/javascript1.4", "text/javascript1.5", "text/jscript", "text/livescript",
		"text/x-ecmascript", "text/x-javascript":
		return true
	}
	return false
}

func htmlAttribute(node *html.Node, name string) string {
	for _, attr := range node.Attr {
		if attr.Namespace == "" && attr.Key == name {
			return attr.Val
		}
	}
	return ""
}

func escapeScriptEndTags(js []byte) []byte {
	return escapeRawTextEndTag(js, "</script", `\x3c`)
}

func escapeStyleEndTags(css []byte) []byte {
	return escapeRawTextEndTag(css, "</style", `\3c `)
}

func escapeRawTextEndTag(data []byte, endTag, replacement string) []byte {
	var out bytes.Buffer
	for index := 0; index+len(endTag) <= len(data); index++ {
		if data[index] != '<' || !strings.EqualFold(string(data[index:index+len(endTag)]), endTag) {
			continue
		}
		if out.Len() == 0 {
			out.Grow(len(data) + len(replacement) - 1)
		}
		out.Write(data[:index])
		out.WriteString(replacement)
		data = data[index+1:]
		index = -1
	}
	if out.Len() == 0 {
		return data
	}
	out.Write(data)
	return out.Bytes()
}

func minifyAsset(loader string, input []byte) ([]byte, error) {
	cmd := exec.Command("npx", "esbuild", "--loader="+loader, "--minify", "--target=es2022")
	cmd.Stdin = bytes.NewReader(input)
	var out bytes.Buffer
	var stderr bytes.Buffer
	cmd.Stdout = &out
	cmd.Stderr = &stderr
	if err := cmd.Run(); err != nil {
		msg := strings.TrimSpace(stderr.String())
		if msg == "" {
			msg = err.Error()
		}
		return nil, fmt.Errorf("minify %s: %s", loader, msg)
	}
	return out.Bytes(), nil
}
