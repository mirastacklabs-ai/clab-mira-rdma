// SPDX-License-Identifier: Apache-2.0

package main

import (
	"bytes"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestRunFatTree(t *testing.T) {
	d := t.TempDir()
	var out bytes.Buffer
	args := []string{"fat-tree", "--spines", "2", "--leaves", "4", "--hcas-per-leaf", "2",
		"--net", filepath.Join(d, "f.net"), "--root-guids", filepath.Join(d, "root_guids")}
	if err := run(args, &out); err != nil {
		t.Fatal(err)
	}
	want, _ := os.ReadFile("../../internal/ibfab/testdata/fat-2-4-2.net")
	got, _ := os.ReadFile(filepath.Join(d, "f.net"))
	if !bytes.Equal(got, want) {
		t.Error("net file differs from the library golden")
	}
	if r, _ := os.ReadFile(filepath.Join(d, "root_guids")); !strings.HasPrefix(string(r), "0x0002c90200000101\n0x0002c90200000102\n") {
		t.Errorf("root_guids %q", r)
	}
}

func TestRunErrors(t *testing.T) {
	var out bytes.Buffer
	for _, a := range [][]string{nil, {"mesh"}, {"fat-tree", "--spines", "0"}, {"dragonfly", "--bogus"}} {
		if err := run(a, &out); err == nil {
			t.Errorf("%v: no error", a)
		}
	}
}
