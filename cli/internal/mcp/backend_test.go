// SPDX-License-Identifier: Apache-2.0

package mcp

import (
	"strings"
	"testing"
	"testing/fstest"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/labspec"
)

func TestLineWriter(t *testing.T) {
	var got []string
	w := &lineWriter{fn: func(l string) { got = append(got, l) }}
	_, _ = w.Write([]byte("one\ntw"))
	_, _ = w.Write([]byte("o\n\nthree"))
	if strings.Join(got, "|") != "one|two" {
		t.Fatalf("lines %v", got)
	}
	if w.String() != "one\ntwo\n\nthree" {
		t.Fatalf("text %q", w.String())
	}
}

func TestEngineBackendLabInfo(t *testing.T) {
	l := &labspec.Lab{Manifest: labspec.Manifest{ID: "m9-x", Module: "M9", Title: "X",
		Tasks: []labspec.Task{{ID: "t1", Title: "One"}}, Checks: []labspec.Check{{ID: "c1", Task: "t1", Desc: "d"}}},
		FS: fstest.MapFS{"README.md": {Data: []byte("# X\n\n## What's real vs modelled\nreal bits\n")}}}
	b := &EngineBackend{Labs: []*labspec.Lab{l}}
	if s, err := b.LabInfo("m9", "real-vs-modelled"); err != nil || !strings.Contains(s, "real bits") {
		t.Fatalf("%q %v", s, err)
	}
	if s, err := b.LabInfo("m9-x", "tasks"); err != nil || !strings.Contains(s, "c1: d") {
		t.Fatalf("%q %v", s, err)
	}
	if _, err := b.LabInfo("m9-x", "teacher"); err == nil || err.Error() != "lab m9-x has no teacher notes yet" {
		t.Fatalf("teacher: %v", err)
	}
	l.FS = fstest.MapFS{"README.md": {Data: []byte("# X\n")}}
	if _, err := b.LabInfo("m9-x", "real-vs-modelled"); err == nil || err.Error() != "lab m9-x has no real-vs-modelled section" {
		t.Fatalf("rvm: %v", err)
	}
}
