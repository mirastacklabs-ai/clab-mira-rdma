// SPDX-License-Identifier: Apache-2.0

package lab

import (
	"context"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/course"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/labspec"
)

// taggedLab is the fixture lab with a third task and task-tagged solution steps fix-t1, fix-t2, fix-t3.
func taggedLab(base *labspec.Lab) *labspec.Lab {
	l := *base
	zero := 0
	l.Tasks = append(append([]labspec.Task(nil), base.Tasks...), labspec.Task{ID: "t3", Title: "Third"})
	l.Checks = append(append([]labspec.Check(nil), base.Checks...),
		labspec.Check{ID: "t3-x", Task: "t3", Desc: "third", Node: "h2", Cmd: "t3check", Expect: labspec.Expect{Exit: &zero}, Hints: []string{"h"}})
	l.Solution = []labspec.Step{
		{Node: "h1", Cmd: "fix-t1", Task: "t1"},
		{Node: "h2", Cmd: "fix-t2", Task: "t2"},
		{Node: "h2", Cmd: "fix-t3", Task: "t3"},
	}
	return &l
}

// taggedHarness wires fakes in which each check passes once its task's fix command ran.
func taggedHarness(t *testing.T) (*harness, *course.File, map[string]bool) {
	t.Helper()
	h, f := progHarness(t)
	h.e.Labs = []*labspec.Lab{taggedLab(h.e.Labs[0])}
	done := map[string]bool{}
	h.ex.handler = func(_, cmd string) (string, int, error) {
		if strings.HasPrefix(cmd, "fix-") {
			done[cmd] = true
			return "", 0, nil
		}
		ok := func(fix string) int { return map[bool]int{true: 0, false: 1}[done[fix]] }
		switch cmd {
		case "ping -c1 10.0.0.2":
			return "", ok("fix-t1"), nil
		case "ip addr":
			return map[bool]string{true: "inet 10.0.0.1/24", false: ""}[done["fix-t1"]], 0, nil
		case "cat /root/bw.txt":
			return map[bool]string{true: "avg 42.5", false: ""}[done["fix-t2"]], 0, nil
		case "t3check":
			return "", ok("fix-t3"), nil
		}
		return "", 0, nil
	}
	return h, f, done
}

func idx(calls []string, sub string) int {
	for i, c := range calls {
		if strings.Contains(c, sub) {
			return i
		}
	}
	return -1
}

func TestVerifyPerTask(t *testing.T) {
	h, _, _ := taggedHarness(t)
	if err := h.e.Verify(context.Background(), h.e.Labs[0]); err != nil {
		t.Fatal(err)
	}
	c := h.ex.calls
	order := []string{"fix-t1", "ping -c1", "fix-t2", "cat /root/bw.txt", "fix-t3", "t3check"}
	last := -1
	for _, s := range order {
		i := -1
		for j := last + 1; j < len(c); j++ {
			if strings.Contains(c[j], s) {
				i = j
				break
			}
		}
		if i < 0 {
			t.Fatalf("%q not run in order after %d: %v", s, last, c)
		}
		last = i
	}
}

func TestVerifyPerTaskFailsEarly(t *testing.T) {
	h, _, done := taggedHarness(t)
	inner := h.ex.handler
	h.ex.handler = func(c, cmd string) (string, int, error) {
		if cmd == "fix-t1" {
			done[cmd] = false // the step "runs" but does nothing
			return "", 0, nil
		}
		return inner(c, cmd)
	}
	err := h.e.Verify(context.Background(), h.e.Labs[0])
	if err == nil || !strings.Contains(err.Error(), "task t1: checks failing after its steps") {
		t.Fatalf("err %v", err)
	}
	if idx(h.ex.calls, "fix-t2") >= 0 {
		t.Fatal("t2 steps ran")
	}
}

// writeProg writes a progress file for the tagged lab.
func writeProg(t *testing.T, f *course.File, l *labspec.Lab, fn func(p *course.Progress)) {
	t.Helper()
	p := course.NewProgress()
	fn(p)
	if err := f.Save(p); err != nil {
		t.Fatal(err)
	}
}

func progAt(t0 time.Time, l *labspec.Lab, current string, learner ...string) func(p *course.Progress) {
	return func(p *course.Progress) {
		p.Touch(l, t0)
		for _, id := range learner {
			p.RecordCheck(l, id, true, course.ByLearner, t0)
		}
		p.Labs[l.ID].CurrentTask = current
	}
}

func TestResumeReplaysPriorTasks(t *testing.T) {
	h, f, _ := taggedHarness(t)
	l := h.e.Labs[0]
	writeProg(t, f, l, progAt(time.Unix(500, 0), l, "t3", "t1-ping"))
	task, err := h.e.Resume(context.Background(), "")
	if err != nil || task != "t3" {
		t.Fatalf("task %q err %v", task, err)
	}
	if idx(h.ex.calls, "fix-t1") < 0 || idx(h.ex.calls, "fix-t2") < 0 || idx(h.ex.calls, "fix-t3") >= 0 {
		t.Fatalf("calls %v", h.ex.calls)
	}
	cs := loadProg(t, f).Labs[l.ID].Checks
	if cs["t1-ping"].By != course.ByLearner || cs["t1-addr"].By != course.ByReplayed || cs["t2-bw"].By != course.ByReplayed {
		t.Fatalf("marks %v %v %v", cs["t1-ping"].By, cs["t1-addr"].By, cs["t2-bw"].By)
	}
	if st, _ := h.e.Store.Load(); st.Active["ctx"] == nil || st.Active["ctx"].Replaying {
		t.Fatalf("state %+v", st.Active["ctx"])
	}
}

func TestResumeDefaultsToMostRecent(t *testing.T) {
	h, f, _ := taggedHarness(t)
	a := h.e.Labs[0]
	b := *a
	b.ID = "t0-other"
	h.e.Labs = []*labspec.Lab{a, &b}
	writeProg(t, f, a, func(p *course.Progress) {
		progAt(time.Unix(900, 0), a, "t1")(p)
		progAt(time.Unix(100, 0), &b, "t1")(p)
	})
	// a is newer
	if _, err := h.e.Resume(context.Background(), ""); err != nil {
		t.Fatal(err)
	}
	if st, _ := h.e.Store.Load(); st.Active["ctx"].Lab != a.ID {
		t.Fatalf("resumed %s", st.Active["ctx"].Lab)
	}
	if err := h.e.Stop(context.Background(), false); err != nil {
		t.Fatal(err)
	}
	writeProg(t, f, a, func(p *course.Progress) {
		progAt(time.Unix(100, 0), a, "t1")(p)
		progAt(time.Unix(900, 0), &b, "t1")(p)
	})
	if _, err := h.e.Resume(context.Background(), ""); err != nil {
		t.Fatal(err)
	}
	if st, _ := h.e.Store.Load(); st.Active["ctx"].Lab != "t0-other" {
		t.Fatalf("resumed %s", st.Active["ctx"].Lab)
	}
}

func TestResumeNothingInProgress(t *testing.T) {
	h, _, _ := taggedHarness(t)
	if _, err := h.e.Resume(context.Background(), ""); err == nil || !strings.Contains(err.Error(), "no lab in progress; start one with mira lab start <lab>") {
		t.Fatalf("err %v", err)
	}
}

func TestResumeWhileActiveFails(t *testing.T) {
	h, f, _ := taggedHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	st0, _ := os.ReadFile(h.e.Store.Path)
	pr0, _ := os.ReadFile(f.Path)
	_, err := h.e.Resume(ctx, "")
	if err == nil || !strings.Contains(err.Error(), "t0-fixture") || !strings.Contains(err.Error(), "mira lab stop") {
		t.Fatalf("err %v", err)
	}
	st1, _ := os.ReadFile(h.e.Store.Path)
	pr1, _ := os.ReadFile(f.Path)
	if string(st0) != string(st1) || string(pr0) != string(pr1) {
		t.Fatal("state or progress changed")
	}
}

func TestResumeCancelledKeepsActiveNoMarks(t *testing.T) {
	h, f, _ := taggedHarness(t)
	l := h.e.Labs[0]
	writeProg(t, f, l, progAt(time.Unix(500, 0), l, "t3", "t1-ping"))
	ctx, cancel := context.WithCancel(context.Background())
	inner := h.ex.handler
	h.ex.handler = func(c, cmd string) (string, int, error) {
		if cmd == "fix-t2" {
			cancel()
		}
		return inner(c, cmd)
	}
	if _, err := h.e.Resume(ctx, ""); err == nil {
		t.Fatal("want cancellation error")
	}
	st, _ := h.e.Store.Load()
	if st.Active["ctx"] == nil || st.Active["ctx"].Replaying {
		t.Fatalf("state %+v", st.Active["ctx"])
	}
	cs := loadProg(t, f).Labs[l.ID].Checks
	for id, c := range cs {
		if c.Attempts > 1 || (c.Passed != nil && c.By != course.ByLearner) {
			t.Fatalf("mark written for %s: %+v", id, c)
		}
	}
}

func TestResumeMissingCurrentTask(t *testing.T) {
	h, f, _ := taggedHarness(t)
	l := h.e.Labs[0]
	writeProg(t, f, l, progAt(time.Unix(500, 0), l, "t9", "t1-ping", "t1-addr"))
	task, err := h.e.Resume(context.Background(), "")
	if err != nil || task != "t2" {
		t.Fatalf("task %q err %v", task, err)
	}
}

func TestResumeUntaggedLab(t *testing.T) {
	h, f := progHarness(t)
	l := h.e.Labs[0]
	writeProg(t, f, l, progAt(time.Unix(500, 0), l, "t2", "t1-ping", "t1-addr"))
	if _, err := h.e.Resume(context.Background(), ""); err == nil || !strings.Contains(err.Error(), "has no task-tagged solution steps") {
		t.Fatalf("err %v", err)
	}
	if _, err := h.e.DemoFix(context.Background(), "t1"); err == nil {
		t.Fatal("want error without active lab")
	}
}

func TestStartMarksInProgress(t *testing.T) {
	h, f := progHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	if s := loadProg(t, f).Labs["t0-fixture"].Status; s != course.InProgress {
		t.Fatalf("status %s", s)
	}
	if err := h.e.Stop(ctx, false); err != nil {
		t.Fatal(err)
	}
	task, err := h.e.Resume(ctx, "")
	if err != nil || task != "t1" {
		t.Fatalf("task %q err %v", task, err)
	}
	if st, _ := h.e.Store.Load(); st.Active["ctx"] == nil {
		t.Fatal("not resumed")
	}
}

func TestRedoTaskClearsMarks(t *testing.T) {
	h, f, _ := taggedHarness(t)
	ctx := context.Background()
	l := h.e.Labs[0]
	writeProg(t, f, l, func(p *course.Progress) {
		progAt(time.Unix(500, 0), l, "t3", "t1-ping")(p)
		p.RecordCheck(l, "t2-bw", true, course.ByAssisted, time.Unix(600, 0))
	})
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	setActive(t, h, func(a *Active) { a.Demo = map[string]bool{"t2": true} })
	if err := h.e.RedoTask(ctx, "t2"); err != nil {
		t.Fatal(err)
	}
	cs := loadProg(t, f).Labs[l.ID].Checks
	if cs["t2-bw"].Passed != nil || cs["t1-addr"].By != course.ByReplayed || cs["t1-ping"].By != course.ByLearner {
		t.Fatalf("t2-bw %+v t1-addr %+v t1-ping %+v", cs["t2-bw"], cs["t1-addr"], cs["t1-ping"])
	}
	st, _ := h.e.Store.Load()
	if st.Active["ctx"].Demo["t2"] || st.Active["ctx"].Replaying {
		t.Fatalf("state %+v", st.Active["ctx"])
	}
	if idx(h.ex.calls, "fix-t2") >= 0 {
		t.Fatal("t2 steps replayed")
	}
}

func TestDemoFixMarksAssistedAndHints(t *testing.T) {
	h, f, _ := taggedHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	out, err := h.e.DemoFix(ctx, "t2")
	if err != nil || !strings.Contains(out, "fix-t2") {
		t.Fatalf("out %q err %v", out, err)
	}
	if _, _, err := h.e.Check(ctx, ""); err != nil {
		t.Fatal(err)
	}
	c := loadProg(t, f).Labs["t0-fixture"].Checks["t2-bw"]
	if c.By != course.ByAssisted || c.Hints != 1 {
		t.Fatalf("t2-bw %+v", c)
	}
	st, _ := h.e.Store.Load()
	if st.Active["ctx"].Hints["t2-bw"] != 1 {
		t.Fatalf("hints %v", st.Active["ctx"].Hints)
	}
}

func TestApplyRejectsUnknownNode(t *testing.T) {
	h, _, _ := taggedHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	n := len(h.ex.calls)
	_, _, _, err := h.e.Apply(ctx, "host", "id", "")
	if err == nil || err.Error() != `unknown node "host" in lab t0-fixture` {
		t.Fatalf("err %v", err)
	}
	if len(h.ex.calls) != n {
		t.Fatal("something ran")
	}
	if _, _, marked, err := h.e.Apply(ctx, "h1", "id", ""); err != nil || marked != "t1" {
		t.Fatalf("marked %q err %v", marked, err)
	}
	if st, _ := h.e.Store.Load(); !st.Active["ctx"].Demo["t1"] {
		t.Fatalf("demo %v", st.Active["ctx"].Demo)
	}
}

func TestResetClearsStaleReplaying(t *testing.T) {
	h, f, _ := taggedHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	setActive(t, h, func(a *Active) { a.Replaying = true }) // as left by a killed replay
	if err := h.e.Reset(ctx); err != nil {
		t.Fatal(err)
	}
	if err := h.e.Solution(ctx, true, true); err != nil {
		t.Fatal(err)
	}
	if _, _, err := h.e.Check(ctx, ""); err != nil {
		t.Fatal(err)
	}
	if by := loadProg(t, f).Labs["t0-fixture"].Checks["t1-ping"].By; by != course.ByLearner {
		t.Fatalf("by %s, want learner", by)
	}
}

func TestApplyMarksTheNamedTaskAndCountsItsHints(t *testing.T) {
	h, f, _ := taggedHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	_, _, marked, err := h.e.Apply(ctx, "h1", "id", "t2")
	if err != nil || marked != "t2" {
		t.Fatalf("marked %q err %v", marked, err)
	}
	st, _ := h.e.Store.Load()
	a := st.Active["ctx"]
	if !a.Demo["t2"] || a.Demo["t1"] || a.Hints["t2-bw"] != 1 || a.Hints["t1-ping"] != 0 {
		t.Fatalf("demo %v hints %v", a.Demo, a.Hints)
	}
	if c := loadProg(t, f).Labs["t0-fixture"].Checks["t2-bw"]; c == nil || c.Hints != 1 {
		t.Fatalf("t2-bw %+v", c)
	}
}

func TestApplyRejectsUnknownTask(t *testing.T) {
	h, _, _ := taggedHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	n := len(h.ex.calls)
	_, _, _, err := h.e.Apply(ctx, "h1", "id", "t9")
	if err == nil || !strings.Contains(err.Error(), `no task "t9"`) || !strings.Contains(err.Error(), "t1, t2, t3") {
		t.Fatalf("err %v", err)
	}
	if len(h.ex.calls) != n {
		t.Fatal("something ran")
	}
}

func TestResumeSeedsHintCountersFromRecord(t *testing.T) {
	h, f, _ := taggedHarness(t)
	l := h.e.Labs[0]
	writeProg(t, f, l, func(p *course.Progress) {
		progAt(time.Unix(500, 0), l, "t3", "t1-ping")(p)
		p.RecordHint(l, "t1-ping", 2, time.Unix(500, 0))
	})
	if _, err := h.e.Resume(context.Background(), ""); err != nil {
		t.Fatal(err)
	}
	st, _ := h.e.Store.Load()
	if got := st.Active["ctx"].Hints["t1-ping"]; got != 2 {
		t.Fatalf("hints %v", st.Active["ctx"].Hints)
	}
}
