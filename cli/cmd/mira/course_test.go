// SPDX-License-Identifier: Apache-2.0

package main

import (
	"bytes"
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"testing/fstest"
	"time"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/course"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/labspec"
)

type fakeBackend struct {
	labs      []*labspec.Lab
	file      course.File
	confirm   bool
	asked     string
	resumed   string
	telemetry bool
	started   string
	landing   string
	redone    string
}

func (f *fakeBackend) Labs() []*labspec.Lab                { return f.labs }
func (f *fakeBackend) Progress() (*course.Progress, error) { return f.file.Load() }
func (f *fakeBackend) Resume(_ context.Context, id string, telemetry bool) (string, error) {
	f.telemetry = telemetry
	f.resumed = id
	f.started = id
	if id == "" {
		f.started = "m5-ecn-dcqcn" // the engine picks the lab itself
	}
	return f.landing, nil
}
func (f *fakeBackend) ActiveLab() (string, error)                 { return f.started, nil }
func (f *fakeBackend) RedoTask(_ context.Context, t string) error { f.redone = t; return nil }
func (f *fakeBackend) ForgetProgress(_ context.Context, id string) error {
	p, _ := f.file.Load()
	if id == "" {
		p.Labs = map[string]*course.LabProgress{}
	} else {
		delete(p.Labs, id)
	}
	return f.file.Save(p)
}
func (f *fakeBackend) Confirm(p string) bool { f.asked = p; return f.confirm }

func mkLab(id, module, title string, requires []string, tasks ...string) *labspec.Lab {
	l := &labspec.Lab{FS: fstest.MapFS{"lab.yaml": {Data: []byte("id: " + id + "\n")}}}
	l.ID, l.Module, l.Title, l.Requires = id, module, title, requires
	for _, t := range tasks {
		l.Tasks = append(l.Tasks, labspec.Task{ID: t, Title: "Size the headroom"})
		l.Checks = append(l.Checks, labspec.Check{ID: t + "-c", Task: t})
	}
	return l
}

func courseFixture(t *testing.T) *fakeBackend {
	t.Helper()
	now := time.Date(2026, 12, 8, 10, 0, 0, 0, time.UTC)
	labs := []*labspec.Lab{
		mkLab("m0-basics", "M0", "RDMA basics", nil, "t1"),
		mkLab("m3-pfc-lossless", "M3", "PFC lossless", nil, "t1", "t2", "t3"),
		mkLab("m5-ecn-dcqcn", "M5", "ECN and DCQCN", []string{"m3-pfc-lossless"}, "t1"),
	}
	f := course.File{Path: filepath.Join(t.TempDir(), "progress.json")}
	p := course.NewProgress()
	p.RecordCheck(labs[0], "t1-c", true, course.ByLearner, now)
	p.RecordCheck(labs[1], "t1-c", true, course.ByAssisted, now)
	p.Refresh(labs[0])
	p.Refresh(labs[1])
	if err := f.Save(p); err != nil {
		t.Fatal(err)
	}
	return &fakeBackend{labs: labs, file: f, landing: "t3"}
}

func runCourse(t *testing.T, b *fakeBackend, args ...string) (string, error) {
	t.Helper()
	var out bytes.Buffer
	c := newCourseWith(&out, func() (courseBackend, error) { return b, nil }, nil)
	c.SetOut(&out)
	c.SetArgs(args)
	err := c.Execute()
	return out.String(), err
}

func TestCourseText(t *testing.T) {
	out, err := runCourse(t, courseFixture(t))
	if err != nil {
		t.Fatal(err)
	}
	want := `Course: 1 of 3 labs done

M0  ✓ m0-basics                RDMA basics
M3  ◐ m3-pfc-lossless          PFC lossless (1/3 tasks, at t2) ◆
M5  ○ m5-ecn-dcqcn             ECN and DCQCN  [recommended first: m3-pfc-lossless]

✓ done  ◐ in progress  ○ not started  ◆ has assisted checks
`
	if out != want {
		t.Errorf("got:\n%s\nwant:\n%s", out, want)
	}
}

func TestCourseJSONMatchesBuildMap(t *testing.T) {
	b := courseFixture(t)
	out, err := runCourse(t, b, "--json")
	if err != nil {
		t.Fatal(err)
	}
	p, _ := b.file.Load()
	want, _ := json.Marshal(course.BuildMap(b.labs, p))
	var got, exp any
	if err := json.Unmarshal([]byte(out), &got); err != nil {
		t.Fatal(err)
	}
	_ = json.Unmarshal(want, &exp)
	gb, _ := json.Marshal(got)
	eb, _ := json.Marshal(exp)
	if string(gb) != string(eb) {
		t.Errorf("got %s\nwant %s", gb, eb)
	}
}

func TestCourseForgetNeedsConfirm(t *testing.T) {
	b := courseFixture(t)
	before, _ := os.ReadFile(b.file.Path)
	out, err := runCourse(t, b, "forget", "m3-pfc-lossless")
	if err != nil {
		t.Fatal(err)
	}
	after, _ := os.ReadFile(b.file.Path)
	if string(before) != string(after) || !strings.Contains(out, "Nothing deleted") {
		t.Errorf("file changed or no notice: %q", out)
	}
	if _, err := runCourse(t, b, "forget"); err != nil || !strings.Contains(b.asked, "ALL") {
		t.Errorf("all-forget prompt %q err %v", b.asked, err)
	}
	if _, err := runCourse(t, b, "forget", "m3-pfc-lossless", "--yes"); err != nil {
		t.Fatal(err)
	}
	p, _ := b.file.Load()
	if p.Labs["m3-pfc-lossless"] != nil || p.Labs["m0-basics"] == nil {
		t.Errorf("wrong labs left: %v", p.Labs)
	}
	if _, err := runCourse(t, b, "forget", "--yes"); err != nil {
		t.Fatal(err)
	}
	if p, _ = b.file.Load(); len(p.Labs) != 0 {
		t.Errorf("labs left: %v", p.Labs)
	}
}

func TestCourseResumePrintsLanding(t *testing.T) {
	b := courseFixture(t)
	out, err := runCourse(t, b, "resume", "m3-pfc-lossless")
	if err != nil || out != "Resumed m3-pfc-lossless at t3: Size the headroom\n" || b.resumed != "m3-pfc-lossless" {
		t.Errorf("out=%q err=%v", out, err)
	}
	// no lab given: the engine picked m5, which shares task ids with m3
	b.landing = "t1"
	out, _ = runCourse(t, b, "resume")
	if out != "Resumed m5-ecn-dcqcn at t1: Size the headroom\n" {
		t.Errorf("out=%q", out)
	}
	b.landing = ""
	out, _ = runCourse(t, b, "resume")
	if out != "Resumed m5-ecn-dcqcn: every task is already done\n" {
		t.Errorf("out=%q", out)
	}
}

func TestCourseRedoAndExport(t *testing.T) {
	b := courseFixture(t)
	if _, err := runCourse(t, b, "redo", "t2"); err != nil || b.redone != "t2" {
		t.Errorf("redone=%q err=%v", b.redone, err)
	}
	out, err := runCourse(t, b, "export")
	if err != nil || !strings.HasPrefix(out, "# Course progress") {
		t.Errorf("md: %q %v", out, err)
	}
	f := filepath.Join(t.TempDir(), "p.json")
	if _, err := runCourse(t, b, "export", "--format", "json", "-o", f); err != nil {
		t.Fatal(err)
	}
	data, _ := os.ReadFile(f)
	if !json.Valid(data) {
		t.Errorf("not json: %s", data)
	}
	if _, err := runCourse(t, b, "export", "--format", "xml"); err == nil {
		t.Error("bad format accepted")
	}
}

func TestCourseResumeStartsWithTelemetryByDefault(t *testing.T) {
	b := courseFixture(t)
	if _, err := runCourse(t, b, "resume", "m3-pfc-lossless"); err != nil || !b.telemetry {
		t.Fatalf("telemetry %v err %v", b.telemetry, err)
	}
	if _, err := runCourse(t, b, "resume", "m3-pfc-lossless", "--no-telemetry"); err != nil || b.telemetry {
		t.Fatalf("telemetry %v err %v with --no-telemetry", b.telemetry, err)
	}
}
