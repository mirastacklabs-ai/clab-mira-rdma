// SPDX-License-Identifier: Apache-2.0

package main

import (
	"bytes"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestGenDocsWritesReference(t *testing.T) {
	root := newRoot(stubProbe{goos: "linux"}, &bytes.Buffer{}, false)
	dir := t.TempDir()
	root.SetArgs([]string{"gen-docs", dir})
	if err := root.Execute(); err != nil {
		t.Fatal(err)
	}
	b, err := os.ReadFile(filepath.Join(dir, "cli.md"))
	if err != nil {
		t.Fatal(err)
	}
	got := string(b)
	for _, want := range []string{"## `mira`", "### `mira doctor`", "#### `mira lab start`", "`--no-telemetry`"} {
		if !strings.Contains(got, want) {
			t.Errorf("reference lacks %q", want)
		}
	}
	for _, not := range []string{"# `mira gen-docs`", "# `mira lab verify`"} { // hidden commands stay out
		if strings.Contains(got, not) {
			t.Errorf("reference lists hidden command %q", not)
		}
	}
}
