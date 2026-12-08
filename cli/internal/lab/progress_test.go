// SPDX-License-Identifier: Apache-2.0

package lab

import (
	"bytes"
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"testing/fstest"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/course"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/labspec"
)

func progHarness(t *testing.T) (*harness, *course.File) {
	t.Helper()
	h := newHarness(t)
	f := &course.File{Path: filepath.Join(h.e.Home, "progress.json")}
	h.e.Progress = f
	h.e.Err = &bytes.Buffer{}
	return h, f
}

func loadProg(t *testing.T, f *course.File) *course.Progress {
	t.Helper()
	p, err := f.Load()
	if err != nil {
		t.Fatal(err)
	}
	return p
}

func setActive(t *testing.T, h *harness, fn func(a *Active)) {
	t.Helper()
	st, err := h.e.Store.Load()
	if err != nil {
		t.Fatal(err)
	}
	fn(st.Active["ctx"])
	if err := h.e.Store.Save(st); err != nil {
		t.Fatal(err)
	}
}

// applyRaw runs the lab's solution steps like a learner typing them: no demonstration window opens (unlike
// Solution(apply)).
func applyRaw(t *testing.T, h *harness) {
	t.Helper()
	st, err := h.e.Store.Load()
	if err != nil {
		t.Fatal(err)
	}
	a := st.Active["ctx"]
	if err := h.e.applySolution(context.Background(), h.e.Labs[0], a.Name); err != nil {
		t.Fatal(err)
	}
}

func TestCheckRecordsLearnerPass(t *testing.T) {
	h, f := progHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	applyRaw(t, h)
	if _, _, err := h.e.Check(ctx, ""); err != nil {
		t.Fatal(err)
	}
	c := loadProg(t, f).Labs["t0-fixture"].Checks["t1-ping"]
	if c == nil || c.By != course.ByLearner || c.Attempts != 1 || c.Passed == nil {
		t.Fatalf("t1-ping progress: %+v", c)
	}
}

func TestHintRecordsMax(t *testing.T) {
	h, f := progHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	for range 2 {
		if err := h.e.Hint(ctx, "t1-ping"); err != nil {
			t.Fatal(err)
		}
	}
	if n := loadProg(t, f).Labs["t0-fixture"].Checks["t1-ping"].Hints; n != 2 {
		t.Fatalf("hints %d, want 2", n)
	}
	if err := h.e.Reset(ctx); err != nil {
		t.Fatal(err)
	}
	if _, err := h.e.HintText(ctx, "t1-ping"); err != nil {
		t.Fatal(err)
	}
	if n := loadProg(t, f).Labs["t0-fixture"].Checks["t1-ping"].Hints; n != 2 {
		t.Fatalf("hints after reset %d, want 2", n)
	}
	st, _ := h.e.Store.Load()
	if n := st.Active["ctx"].Hints["t1-ping"]; n != 1 {
		t.Fatalf("state hints %d, want 1", n)
	}
}

func TestDemoWindowMarksAssisted(t *testing.T) {
	h, f := progHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	setActive(t, h, func(a *Active) { a.Demo = map[string]bool{"t2": true} })
	applyRaw(t, h)
	if _, _, err := h.e.Check(ctx, ""); err != nil {
		t.Fatal(err)
	}
	cs := loadProg(t, f).Labs["t0-fixture"].Checks
	if cs["t2-bw"].By != course.ByAssisted || cs["t1-ping"].By != course.ByLearner {
		t.Fatalf("t2-bw=%s t1-ping=%s", cs["t2-bw"].By, cs["t1-ping"].By)
	}
	if err := h.e.Reset(ctx); err != nil {
		t.Fatal(err)
	}
	if st, _ := h.e.Store.Load(); st.Active["ctx"].Demo != nil {
		t.Fatal("reset clears the instance flag; the course record keeps the window until redo")
	}
}

func TestReplayMarksReplayed(t *testing.T) {
	h, f := progHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	setActive(t, h, func(a *Active) { a.Replaying = true })
	applyRaw(t, h)
	_, _, _ = h.e.Check(ctx, "")
	if by := loadProg(t, f).Labs["t0-fixture"].Checks["t1-ping"].By; by != course.ByReplayed {
		t.Fatalf("by %s", by)
	}
}

func TestStopWarnsUnfinishedTask(t *testing.T) {
	h, _ := progHarness(t)
	l := *h.e.Labs[0]
	l.Checks = append(append([]labspec.Check(nil), l.Checks...), labspec.Check{ID: "t2-b2", Task: "t2"})
	h.e.Labs = []*labspec.Lab{&l}
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	setActive(t, h, func(a *Active) {
		a.Results = map[string]CheckRecord{"t1-ping": {Pass: true}, "t1-addr": {Pass: true}, "t2-bw": {Pass: true}, "t2-b2": {}}
	})
	h.out.Reset()
	if err := h.e.Stop(ctx, false); err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(h.out.String(), "t2 is unfinished; resume restarts it from the beginning.") {
		t.Fatalf("output %q", h.out.String())
	}
}

func TestProgressCorruptDoesNotBreakCheck(t *testing.T) {
	h, f := progHarness(t)
	ctx := context.Background()
	if err := os.WriteFile(f.Path, []byte("{nope"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	for range 2 {
		if _, _, err := h.e.Check(ctx, ""); err != nil {
			t.Fatal(err)
		}
	}
	if n := strings.Count(h.e.Err.(*bytes.Buffer).String(), "warning: progress not recorded:"); n != 1 {
		t.Fatalf("warnings %d: %q", n, h.e.Err.(*bytes.Buffer).String())
	}
	if b, _ := os.ReadFile(f.Path); string(b) != "{nope" {
		t.Fatalf("file changed: %q", b)
	}
}

func TestProgressNewerVersionNotSaved(t *testing.T) {
	h, f := progHarness(t)
	ctx := context.Background()
	const newer = `{"version": 99, "labs": {}}`
	if err := os.WriteFile(f.Path, []byte(newer), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	if _, _, err := h.e.Check(ctx, ""); err != nil {
		t.Fatal(err)
	}
	if b, _ := os.ReadFile(f.Path); string(b) != newer {
		t.Fatalf("file changed: %q", b)
	}
}

func TestVerifyNeverTouchesProgress(t *testing.T) {
	h, f := progHarness(t)
	if err := h.e.Verify(context.Background(), h.e.Labs[0]); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(f.Path); !os.IsNotExist(err) {
		t.Fatalf("progress.json exists after verify: %v", err)
	}
}

func TestProgressIndependentOfContext(t *testing.T) {
	h, f := progHarness(t)
	ctx := context.Background()
	for _, c := range []string{"a", "b"} {
		h.e.Context = c
		if err := h.e.Start(ctx, "t0-fixture", "mira-"+c); err != nil {
			t.Fatal(err)
		}
		if _, _, err := h.e.Check(ctx, ""); err != nil {
			t.Fatal(err)
		}
	}
	if p := loadProg(t, f); len(p.Labs) != 1 || p.Labs["t0-fixture"].Checks["t1-ping"].Attempts != 2 {
		t.Fatalf("labs %d", len(p.Labs))
	}
}

func TestStartNotesRecommendedFirst(t *testing.T) {
	h, _ := progHarness(t)
	l5 := *h.e.Labs[0]
	l5.ID, l5.Module, l5.Requires = "m5-ecn", "M5", []string{"m3-pfc-lossless"}
	m3 := &labspec.Lab{FS: fstest.MapFS{"lab.yaml": {Data: []byte("id: m3\n")}}}
	m3.ID, m3.Module = "m3-pfc-lossless", "M3"
	h.e.Labs = []*labspec.Lab{m3, &l5}
	if err := h.e.Start(context.Background(), "m5-ecn", ""); err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(h.out.String(), "Recommended first: m3-pfc-lossless (not required)") {
		t.Fatalf("output %q", h.out.String())
	}
	if len(h.clab.deployed) != 1 {
		t.Fatal("lab did not start")
	}
}
