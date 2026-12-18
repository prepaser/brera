package main

import (
	"bytes"
	"html/template"
	"os"
	"strings"
	"testing"
)

func TestWorkspacePackageMetadata(t *testing.T) {
	version, license, err := workspacePackageMetadata("[package]\nversion = \"wrong\"\n[workspace.package]\nversion = \"1.0.0\" # release\nlicense = \"AGPL-3.0-only\"\n[dependencies]\nversion = \"wrong\"\n")
	if err != nil || version != "1.0.0" || license != "AGPL-3.0-only" {
		t.Fatalf("metadata = %q, %q, %v", version, license, err)
	}
	version, license, err = workspacePackageMetadata("[workspace.package] # release\nversion = '1.0.0'\nlicense = 'AGPL-3.0-only'\n")
	if err != nil || version != "1.0.0" || license != "AGPL-3.0-only" {
		t.Fatalf("literal metadata = %q, %q, %v", version, license, err)
	}
	for _, manifest := range []string{
		"", "[package]\nversion = \"1.0.0\"\nlicense = \"AGPL-3.0-only\"",
		"[workspace.package]\nversion = \"\"\nlicense = \"AGPL-3.0-only\"",
		"[workspace.package]\nversion = 2\nlicense = \"AGPL-3.0-only\"",
		"[workspace.package]\nversion = \"2\" junk\nlicense = \"AGPL-3.0-only\"",
	} {
		if _, _, err := workspacePackageMetadata(manifest); err == nil {
			t.Fatalf("accepted invalid metadata: %q", manifest)
		}
	}
}

func TestAboutTemplateEmbedsEscapedMetadata(t *testing.T) {
	page, err := loadAboutMetadata()
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(page.LicenseText, "GNU AFFERO GENERAL PUBLIC LICENSE") || !strings.Contains(page.FontLicense, "SIL OPEN FONT LICENSE") {
		t.Fatal("embedded license texts are missing")
	}
	markup, err := os.ReadFile("runtime/index.html")
	if err != nil {
		t.Fatal(err)
	}
	tmpl, err := template.New("about").Parse(string(markup))
	if err != nil {
		t.Fatal(err)
	}
	var out bytes.Buffer
	page.LicenseText = "</pre><script>bad()</script>"
	page.FontLicense = "font & license"
	if err := tmpl.Execute(&out, page); err != nil {
		t.Fatal(err)
	}
	for _, expected := range []string{"About Brera", page.Version, page.LicenseID, "&lt;/pre&gt;&lt;script&gt;", "font &amp; license"} {
		if !strings.Contains(out.String(), expected) {
			t.Fatalf("missing escaped about content %q", expected)
		}
	}
	if strings.Contains(out.String(), "<script>bad()") {
		t.Fatal("license text became executable markup")
	}
}

func TestAboutInputsCannotBeOverwritten(t *testing.T) {
	for _, path := range []string{"Cargo.toml", "LICENSE", "runtime/THIRD_PARTY_NOTICES", "runtime/fonts/OFL-1.1.txt"} {
		if err := rejectGeneratedOutputAlias("runtime", path); err == nil {
			t.Fatalf("accepted output overwriting %s", path)
		}
	}
}
