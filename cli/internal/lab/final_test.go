// SPDX-License-Identifier: Apache-2.0

package lab

import (
	"context"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/course"
)

// C1: `solution --apply` is a demonstration of every task.
func TestSolutionApplyMarksAssisted(t *testing.T) {
	h, f, _ := taggedHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	if err := h.e.Solution(ctx, true, true); err != nil {
		t.Fatal(err)
	}
	l := h.e.Labs[0]
	if p := loadProg(t, f); !p.DemoOpen(l, "t1") || !p.DemoOpen(l, "t2") || !p.DemoOpen(l, "t3") {
		t.Fatalf("demo windows %v", p.Labs["t0-fixture"].Demo)
	}
	if _, _, err := h.e.Check(ctx, ""); err != nil {
		t.Fatal(err)
	}
	cs := loadProg(t, f).Labs["t0-fixture"].Checks
	for id, c := range cs {
		if c.Passed != nil && c.By != course.ByAssisted {
			t.Fatalf("%s by %s, want assisted", id, c.By)
		}
	}
	if cs["t1-ping"].By != course.ByAssisted || cs["t1-ping"].Hints != 2 || cs["t2-bw"].Hints != 1 {
		t.Fatalf("progress %+v %+v", cs["t1-ping"], cs["t2-bw"])
	}
}

func TestSolutionAbortedMarksNothing(t *testing.T) {
	h, f, _ := taggedHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	h.e.Confirm = func(string) bool { return false }
	if err := h.e.Solution(ctx, true, false); err == nil {
		t.Fatal("want aborted")
	}
	if p := loadProg(t, f); p.DemoOpen(h.e.Labs[0], "t1") {
		t.Fatal("aborted apply opened a window")
	}
}

func TestSolutionPrintRecordsAllHints(t *testing.T) {
	h, f, _ := taggedHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	if err := h.e.Solution(ctx, false, false); err != nil {
		t.Fatal(err)
	}
	p := loadProg(t, f)
	cs := p.Labs["t0-fixture"].Checks
	if cs["t1-ping"].Hints != 2 || cs["t3-x"].Hints != 1 {
		t.Fatalf("hints %+v %+v", cs["t1-ping"], cs["t3-x"])
	}
	if p.DemoOpen(h.e.Labs[0], "t1") {
		t.Fatal("printing the solution opens no demo window")
	}
}

// I2: the window outlives reset, stop and resume; only redo of that task closes it.
func TestDemoWindowSurvivesResetAndStop(t *testing.T) {
	h, f, _ := taggedHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	if _, err := h.e.DemoFix(ctx, "t2"); err != nil {
		t.Fatal(err)
	}
	if err := h.e.Reset(ctx); err != nil {
		t.Fatal(err)
	}
	if err := h.e.Stop(ctx, false); err != nil {
		t.Fatal(err)
	}
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	// The learner retypes what they saw.
	_, _, _ = h.ex.Run(ctx, "c", "fix-t2", time.Second)
	if _, _, err := h.e.Check(ctx, "t2"); err != nil {
		t.Fatal(err)
	}
	if by := loadProg(t, f).Labs["t0-fixture"].Checks["t2-bw"].By; by != course.ByAssisted {
		t.Fatalf("by %s, want assisted", by)
	}
}

func TestRedoClosesOnlyThatTasksWindow(t *testing.T) {
	h, f, _ := taggedHarness(t)
	ctx := context.Background()
	l := h.e.Labs[0]
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	if _, err := h.e.DemoFix(ctx, "t2"); err != nil {
		t.Fatal(err)
	}
	if _, err := h.e.DemoFix(ctx, "t3"); err != nil {
		t.Fatal(err)
	}
	if err := h.e.RedoTask(ctx, "t2"); err != nil {
		t.Fatal(err)
	}
	p := loadProg(t, f)
	if p.DemoOpen(l, "t2") || !p.DemoOpen(l, "t3") {
		t.Fatalf("windows %v", p.Labs[l.ID].Demo)
	}
}

// I1: a failed replay keeps what it touched marked replayed.
func TestFailedReplayStaysReplayed(t *testing.T) {
	h, f, done := taggedHarness(t)
	l := h.e.Labs[0]
	writeProg(t, f, l, progAt(time.Unix(500, 0), l, "t3"))
	inner := h.ex.handler
	h.ex.handler = func(c, cmd string) (string, int, error) {
		if cmd == "fix-t1" {
			done[cmd] = true // applied, but the step reports failure
			return "boom", 1, nil
		}
		return inner(c, cmd)
	}
	if _, err := h.e.Resume(context.Background(), ""); err == nil {
		t.Fatal("want replay failure")
	}
	st, _ := h.e.Store.Load()
	if a := st.Active["ctx"]; a.Replaying || !a.ReplayedTasks["t1"] {
		t.Fatalf("state %+v", a)
	}
	if _, _, err := h.e.Check(context.Background(), "t1"); err != nil {
		t.Fatal(err)
	}
	if by := loadProg(t, f).Labs[l.ID].Checks["t1-ping"].By; by != course.ByReplayed {
		t.Fatalf("by %s, want replayed", by)
	}
}

func TestResetClearsReplayedTasks(t *testing.T) {
	h, _, _ := taggedHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	setActive(t, h, func(a *Active) { a.ReplayedTasks = map[string]bool{"t1": true} })
	if err := h.e.Reset(ctx); err != nil {
		t.Fatal(err)
	}
	if st, _ := h.e.Store.Load(); st.Active["ctx"].ReplayedTasks != nil {
		t.Fatal("reset must clear the replayed set")
	}
}

// M2: results of a replay that started on an older instance are dropped.
func TestFinishReplayIgnoresNewInstance(t *testing.T) {
	h, f, _ := taggedHarness(t)
	ctx := context.Background()
	l := h.e.Labs[0]
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	st, _ := h.e.Store.Load()
	a := st.Active["ctx"]
	rs := []Result{{ID: "t1-ping", Pass: true}}
	if err := h.e.finishReplay(ctx, l, a.Name, a.Started.Add(-time.Second), rs); err != nil {
		t.Fatal(err)
	}
	if c := loadProg(t, f).Labs[l.ID].Checks["t1-ping"]; c != nil && c.Passed != nil {
		t.Fatalf("stale replay results recorded: %+v", c)
	}
}

// I3: naming the current task marks it once.
func TestApplyDedupesNamedAndCurrent(t *testing.T) {
	h, _, _ := taggedHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	_, _, marked, err := h.e.Apply(ctx, "h1", "id", "t1")
	if err != nil || marked != "t1" {
		t.Fatalf("marked %q err %v", marked, err)
	}
}

// I4
func TestHintAllRevealsEveryHint(t *testing.T) {
	h, f, _ := taggedHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	out, err := h.e.HintAllText(ctx, "t1-ping")
	if err != nil || !strings.Contains(out, "no route") || !strings.Contains(out, "ip route add") {
		t.Fatalf("out %q err %v", out, err)
	}
	if n := loadProg(t, f).Labs["t0-fixture"].Checks["t1-ping"].Hints; n != 2 {
		t.Fatalf("hints %d, want 2", n)
	}
	st, _ := h.e.Store.Load()
	if st.Active["ctx"].Hints["t1-ping"] != 2 {
		t.Fatalf("state hints %v", st.Active["ctx"].Hints)
	}
}

// M1
func TestStartNotesUpdatedLab(t *testing.T) {
	h, f := progHarness(t)
	ctx := context.Background()
	l := h.e.Labs[0]
	writeProg(t, f, l, func(p *course.Progress) {
		p.Touch(l, time.Unix(500, 0))
		p.Labs[l.ID].LabDigest = "deadbeef0000"
	})
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(h.out.String(), "t0-fixture changed since you last worked on it") {
		t.Fatalf("no note: %q", h.out.String())
	}
	if lp := loadProg(t, f).Labs[l.ID]; lp.LabDigest != course.LabDigest(l) {
		t.Fatalf("digest %q not adopted", lp.LabDigest)
	}
}

func TestCheckKeepsUpdatedFlagUntilStart(t *testing.T) {
	h, f := progHarness(t)
	ctx := context.Background()
	l := h.e.Labs[0]
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	p := loadProg(t, f)
	p.Labs[l.ID].LabDigest = "deadbeef0000"
	if err := f.Save(p); err != nil {
		t.Fatal(err)
	}
	if _, _, err := h.e.Check(ctx, ""); err != nil {
		t.Fatal(err)
	}
	if !course.BuildMap(h.e.Labs, loadProg(t, f)).Labs[0].Updated {
		t.Fatal("a check must not clear the updated flag")
	}
}

// M3
func TestCheckWarnsThroughErr(t *testing.T) {
	h, _ := progHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	inner := h.ex.handler
	h.ex.handler = func(c, cmd string) (string, int, error) {
		_ = os.WriteFile(h.e.Store.Path, []byte("{"), 0o644) // state breaks while the checks run
		return inner(c, cmd)
	}
	if _, _, err := h.e.Check(ctx, ""); err != nil {
		t.Fatal(err)
	}
	if w := h.e.Err.(interface{ String() string }).String(); !strings.Contains(w, "could not record check results") {
		t.Fatalf("warning not in e.Err: %q", w)
	}
}

// M4
func TestNewerProgressWarnsOnce(t *testing.T) {
	h, f := progHarness(t)
	ctx := context.Background()
	const body = `{"version": 99, "labs": {}}` + "\n"
	if err := os.WriteFile(f.Path, []byte(body), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	if _, _, err := h.e.Check(ctx, ""); err != nil {
		t.Fatal(err)
	}
	w := h.e.Err.(interface{ String() string }).String()
	if strings.Count(w, "newer mira") != 1 {
		t.Fatalf("warnings %q", w)
	}
	if data, _ := os.ReadFile(f.Path); string(data) != body {
		t.Fatalf("newer file overwritten: %q", data)
	}
}
