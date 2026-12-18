package launcher

import (
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestConditionalWriteParsesQuotedETags(t *testing.T) {
	root := t.TempDir()
	file := filepath.Join(root, "save.dat")
	if err := os.WriteFile(file, []byte("original"), 0o600); err != nil {
		t.Fatal(err)
	}
	s := startTestServer(t, root, Config{})
	quoted := `"unrelated,*,value"`
	response := do(t, s, http.MethodPut, "save.dat", strings.NewReader("wrong"), map[string]string{"If-Match": quoted})
	status(t, response, http.StatusPreconditionFailed)
	if data, err := os.ReadFile(file); err != nil || string(data) != "original" {
		t.Fatalf("file = %q, err = %v", data, err)
	}
	response = do(t, s, http.MethodPut, "save.dat", strings.NewReader("updated"), map[string]string{"If-None-Match": quoted})
	status(t, response, http.StatusNoContent)
	if data, err := os.ReadFile(file); err != nil || string(data) != "updated" {
		t.Fatalf("file = %q, err = %v", data, err)
	}
}

func TestConditionalETagComparison(t *testing.T) {
	const current = `"current"`
	for _, test := range []struct {
		header                string
		match, none, wildcard bool
	}{
		{`"other,*,value"`, false, true, false},
		{`"other,tag", W/"current"`, false, false, false},
		{`"other,tag", "current"`, true, false, false},
		{`"other,tag", *`, true, false, true},
		{`"current"junk`, false, true, false},
		{`*junk`, false, true, false},
		{"\u00a0" + current, false, true, false},
	} {
		if got := matchesIfMatch(test.header, current, true); got != test.match {
			t.Errorf("If-Match %q = %v, want %v", test.header, got, test.match)
		}
		if got := matchesIfNoneMatch(test.header, current, true); got != test.none {
			t.Errorf("If-None-Match %q = %v, want %v", test.header, got, test.none)
		}
		if got := hasETagWildcard(test.header); got != test.wildcard {
			t.Errorf("wildcard %q = %v, want %v", test.header, got, test.wildcard)
		}
	}
}
