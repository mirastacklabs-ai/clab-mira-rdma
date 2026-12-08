// SPDX-License-Identifier: Apache-2.0

package mcp

import (
	"strings"
	"testing"
	"testing/fstest"
	"time"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/course"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/lab"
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

func tasksLab() *labspec.Lab {
	return &labspec.Lab{Manifest: labspec.Manifest{ID: "m9-x", Title: "X",
		Tasks:  []labspec.Task{{ID: "t1", Title: "One"}},
		Checks: []labspec.Check{{ID: "c1", Task: "t1", Desc: "d1", Hints: []string{"a", "b", "c"}}, {ID: "c2", Task: "t1", Desc: "d2"}}}}
}

func TestTasksTextActiveLab(t *testing.T) {
	d := &lab.StatusDoc{Lab: "m9-x", Name: "run1", CurrentTask: "t1", Tasks: []lab.TaskDoc{{ID: "t1", Checks: []lab.CheckDoc{
		{ID: "c1", Result: "fail", Reason: "0 frames", Hints: 1, HintsTotal: 3}, {ID: "c2", Result: "pass"}}}}}
	s := tasksText(tasksLab(), d, nil)
	for _, w := range []string{"running as run1", "c1: d1 [fail: 0 frames] (hints 1/3)", "c2: d2 [pass]"} {
		if !strings.Contains(s, w) {
			t.Errorf("missing %q in:\n%s", w, s)
		}
	}
}

func TestTasksTextNotRunning(t *testing.T) {
	if s := tasksText(tasksLab(), nil, nil); !strings.Contains(s, "Status: not running.") || !strings.Contains(s, "c1: d1 [not run] (hints 0/3)") {
		t.Fatalf("no progress:\n%s", s)
	}
	at := time.Now()
	p := course.NewProgress()
	p.Labs["m9-x"] = &course.LabProgress{Status: course.InProgress, CurrentTask: "t1", Checks: map[string]*course.CheckProgress{
		"c1": {Passed: &at, By: course.ByAssisted, Hints: 2}}}
	s := tasksText(tasksLab(), nil, p)
	if !strings.Contains(s, "not running; remembered progress") || !strings.Contains(s, "c1: d1 [passed by assisted] (hints 2/3)") {
		t.Fatalf("with progress:\n%s", s)
	}
	// Through the backend with no engine factory: no active lab can be found, so the lab reads as not running.
	b := &EngineBackend{Labs: []*labspec.Lab{tasksLab()}}
	if s, err := b.LabInfo("m9-x", "tasks"); err != nil || !strings.Contains(s, "not running") {
		t.Fatalf("%q %v", s, err)
	}
}
