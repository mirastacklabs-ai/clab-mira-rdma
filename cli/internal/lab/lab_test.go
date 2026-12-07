// SPDX-License-Identifier: Apache-2.0

package lab

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/labspec"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/runner"
)

type fakeExec struct {
	// handler returns stdout, exit and error for a (container, cmd) pair.
	handler func(container, cmd string) (string, int, error)
	calls   []string
}

func (f *fakeExec) Run(_ context.Context, c, cmd string, _ time.Duration) (string, int, error) {
	f.calls = append(f.calls, c+": "+cmd)
	return f.handler(c, cmd)
}

type fakeClab struct {
	deployed, destroyed []string
	deployErr           error
	destroyErr          error
	leak                bool // Destroy "succeeds" but leaves containers behind
	alive               bool
	foreign             map[string]bool // labs that exist but were not deployed by us
	removed             int
	topoNames           []string
	topos               []string // full topology file content of every deploy
}

func (f *fakeClab) Deploy(_ context.Context, dir, topo, name string) error {
	data, err := os.ReadFile(filepath.Join(dir, topo))
	if err != nil {
		return err
	}
	f.topos = append(f.topos, string(data))
	f.topoNames = append(f.topoNames, strings.SplitN(string(data), "\n", 2)[0])
	f.deployed = append(f.deployed, name)
	f.alive = true
	return f.deployErr
}

func (f *fakeClab) Destroy(_ context.Context, _, _, name string) error {
	f.destroyed = append(f.destroyed, name)
	if f.destroyErr == nil && !f.leak {
		f.alive = false
	}
	return f.destroyErr
}

func (f *fakeClab) Containers(_ context.Context, name string) ([]runner.Container, error) {
	ours := false
	for _, d := range f.deployed {
		ours = ours || d == name
	}
	if !f.foreign[name] && (!f.alive || !ours) {
		return nil, nil
	}
	return []runner.Container{{Name: "clab-x-h1", State: "running"}}, nil
}

func (f *fakeClab) Remove(context.Context, []string) error { f.alive = false; f.removed++; return nil }

func fixtureLab(t *testing.T) *labspec.Lab {
	t.Helper()
	ls, err := labspec.Load(os.DirFS("../labspec/testdata/labs"))
	if err != nil {
		t.Fatal(err)
	}
	return ls[0]
}

type harness struct {
	e    *Engine
	out  *bytes.Buffer
	ex   *fakeExec
	clab *fakeClab
	now  time.Time
}

// newHarness builds an engine over the fixture lab. Fixed checks: t1-ping passes iff the solution ran.
func newHarness(t *testing.T) *harness {
	t.Helper()
	h := &harness{out: &bytes.Buffer{}, clab: &fakeClab{}, now: time.Unix(1000, 0)}
	solved := false
	h.ex = &fakeExec{handler: func(_, cmd string) (string, int, error) {
		switch {
		case strings.HasPrefix(cmd, "ip addr add"):
			solved = true
			return "", 0, nil
		case cmd == "ping -c1 10.0.0.2":
			return "", map[bool]int{true: 0, false: 1}[solved], nil
		case cmd == "ip addr":
			return map[bool]string{true: "inet 10.0.0.1/24", false: ""}[solved], 0, nil
		case cmd == "cat /root/bw.txt":
			return map[bool]string{true: "avg 42.5", false: ""}[solved], 0, nil
		}
		return "", 0, nil
	}}
	dir := t.TempDir()
	h.e = &Engine{
		Labs: []*labspec.Lab{fixtureLab(t)}, Exec: h.ex, Clab: h.clab,
		Store: Store{Path: filepath.Join(dir, "state.json")}, Home: dir, Context: "ctx", Out: h.out,
		Now:     func() time.Time { return h.now },
		Sleep:   func(d time.Duration) { h.now = h.now.Add(d) },
		Rand:    func() string { return "abc123" },
		Confirm: func(string) bool { return true },
	}
	return h
}

func TestEvaluate(t *testing.T) {
	zero, one := 0, 1
	num := func(op string, v float64) labspec.Check {
		return labspec.Check{Expect: labspec.Expect{Number: &labspec.Number{Regex: `bw=([^ ]+)`, Op: op, Value: v}}}
	}
	cases := []struct {
		name   string
		c      labspec.Check
		out    string
		exit   int
		err    error
		pass   bool
		reason string
	}{
		{"exit ok", labspec.Check{Expect: labspec.Expect{Exit: &zero}}, "", 0, nil, true, ""},
		{"exit bad", labspec.Check{Expect: labspec.Expect{Exit: &zero}}, "", 2, nil, false, "exit 2, want 0"},
		{"exit nonzero wanted", labspec.Check{Expect: labspec.Expect{Exit: &one}}, "", 1, nil, true, ""},
		{"exec error", labspec.Check{Expect: labspec.Expect{Exit: &zero}}, "", -1, errors.New("timed out after 1s"), false, "timed out after 1s"},
		{"regex ok", labspec.Check{Expect: labspec.Expect{Regex: `x+`}}, "axxb", 1, nil, true, ""},
		{"regex no match", labspec.Check{Expect: labspec.Expect{Regex: `x+`}}, "abc", 0, nil, false, "does not match"},
		{"number >", num(">", 10), "bw=12.5", 0, nil, true, ""},
		{"number > fails", num(">", 10), "bw=3", 0, nil, false, "value 3, want > 10"},
		{"number >=", num(">=", 3), "bw=3", 0, nil, true, ""},
		{"number <", num("<", 3), "bw=3", 0, nil, false, "want < 3"},
		{"number <=", num("<=", 3), "bw=3", 0, nil, true, ""},
		{"number ==", num("==", 3), "bw=3.0", 0, nil, true, ""},
		{"number no match", num(">", 0), "nothing", 0, nil, false, "no match"},
		{"number bad float", num(">", 0), "bw=abc", 0, nil, false, `"abc" is not a number`},
		{"number exec error", num(">", 0), "", -1, errors.New("boom"), false, "boom"},
	}
	for _, c := range cases {
		r := Evaluate(c.c, c.out, c.exit, c.err)
		if r.Pass != c.pass || !strings.Contains(r.Reason, c.reason) {
			t.Errorf("%s: got pass=%v reason=%q", c.name, r.Pass, r.Reason)
		}
	}
}

func TestStartCheckHintStop(t *testing.T) {
	h := newHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0", ""); err != nil {
		t.Fatal(err)
	}
	if len(h.clab.deployed) != 1 || h.clab.deployed[0] != "mira-t0-fixture" {
		t.Fatalf("deployed %v", h.clab.deployed)
	}
	if err := h.e.Start(ctx, "t0", ""); err == nil || !strings.Contains(err.Error(), "mira lab stop") {
		t.Fatalf("second start: %v", err)
	}
	// An independent context may start its own lab.
	other := *h.e
	other.Context = "other"
	if err := other.Start(ctx, "t0", "mira-other"); err != nil {
		t.Fatal(err)
	}

	_, rs, err := h.e.Check(ctx, "")
	if err != nil || len(rs) != 3 || AllPass(rs) {
		t.Fatalf("check: %v %v", rs, err)
	}
	if _, rs, _ = h.e.Check(ctx, "t2"); len(rs) != 1 || rs[0].ID != "t2-bw" {
		t.Fatalf("task filter: %v", rs)
	}
	if _, _, err = h.e.Check(ctx, "t9"); err == nil {
		t.Fatal("want unknown task error")
	}

	// Hints progress for the first failing check, then stick on the last one.
	for i, want := range []string{"hint 1/2", "hint 2/2", "no more hints"} {
		h.out.Reset()
		if err := h.e.Hint(ctx, ""); err != nil {
			t.Fatal(err)
		}
		if !strings.Contains(h.out.String(), want) || !strings.Contains(h.out.String(), "t1-ping") {
			t.Fatalf("hint %d: %q", i, h.out.String())
		}
	}
	h.out.Reset()
	if err := h.e.Hint(ctx, "t2-bw"); err != nil || !strings.Contains(h.out.String(), "hint 1/1") {
		t.Fatalf("--check: %v %q", err, h.out.String())
	}
	if err := h.e.Hint(ctx, "nope"); err == nil {
		t.Fatal("want unknown check error")
	}

	// Solve, then everything passes and no hint is given.
	if err := h.e.Solution(ctx, true, true); err != nil {
		t.Fatal(err)
	}
	if _, rs, _ = h.e.Check(ctx, ""); !AllPass(rs) {
		t.Fatalf("after solution: %v", rs)
	}
	h.out.Reset()
	if err := h.e.Hint(ctx, ""); err != nil || !strings.Contains(h.out.String(), "All checks pass") {
		t.Fatalf("%v %q", err, h.out.String())
	}

	h.out.Reset()
	if err := h.e.Solution(ctx, false, false); err != nil || !strings.Contains(h.out.String(), "Add the address") {
		t.Fatalf("solution print: %v %q", err, h.out.String())
	}

	if err := h.e.Stop(ctx, false); err != nil {
		t.Fatal(err)
	}
	if ents, err := os.ReadDir(h.e.dir("mira-t0-fixture")); err != nil || len(ents) != 0 {
		t.Errorf("lab dir must be kept but emptied: %v %v", ents, err)
	}
	if _, _, err := h.e.Check(ctx, ""); err == nil {
		t.Error("check after stop should fail")
	}
	if st, _ := h.e.Store.Load(); st.Active["other"] == nil {
		t.Error("stop must not clear other contexts")
	}
}

func TestResetClearsHints(t *testing.T) {
	h := newHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	if err := h.e.Hint(ctx, ""); err != nil {
		t.Fatal(err)
	}
	if err := h.e.Reset(ctx); err != nil {
		t.Fatal(err)
	}
	if len(h.clab.destroyed) != 1 || len(h.clab.deployed) != 2 {
		t.Fatalf("destroyed=%v deployed=%v", h.clab.destroyed, h.clab.deployed)
	}
	h.out.Reset()
	if err := h.e.Hint(ctx, ""); err != nil || !strings.Contains(h.out.String(), "hint 1/2") {
		t.Fatalf("hint level not reset: %q", h.out.String())
	}
}

func TestSolutionAbort(t *testing.T) {
	h := newHarness(t)
	h.e.Confirm = func(string) bool { return false }
	if err := h.e.Start(context.Background(), "t0", ""); err != nil {
		t.Fatal(err)
	}
	if err := h.e.Solution(context.Background(), true, false); err == nil {
		t.Fatal("want abort")
	}
	for _, c := range h.ex.calls {
		if strings.Contains(c, "ip addr add") {
			t.Fatal("solution ran despite abort")
		}
	}
}

func TestStartDeployFailureCleansUp(t *testing.T) {
	h := newHarness(t)
	h.clab.deployErr = errors.New("deploy boom")
	if err := h.e.Start(context.Background(), "t0", ""); err == nil {
		t.Fatal("want error")
	}
	if len(h.clab.destroyed) != 1 {
		t.Errorf("destroyed %v", h.clab.destroyed)
	}
	if st, _ := h.e.Store.Load(); len(st.Active) != 0 {
		t.Errorf("state should stay empty: %v", st.Active)
	}
}

func TestReadyTimeout(t *testing.T) {
	h := newHarness(t)
	h.ex.handler = func(_, _ string) (string, int, error) { return "", 1, nil }
	err := h.e.Start(context.Background(), "t0", "")
	if err == nil || !strings.Contains(err.Error(), "not ready after 30s") {
		t.Fatalf("got %v", err)
	}
	if st, _ := h.e.Store.Load(); st.Active["ctx"] == nil {
		t.Error("lab should stay recorded so `mira lab stop` works")
	}
}

func TestVerify(t *testing.T) {
	h := newHarness(t)
	l := h.e.Labs[0]
	if err := h.e.Verify(context.Background(), l); err != nil {
		t.Fatal(err)
	}
	if got := h.clab.deployed; len(got) != 1 || got[0] != "mira-verify-t0-fixture-abc123" {
		t.Errorf("deployed %v", got)
	}
	if len(h.clab.destroyed) != 1 {
		t.Errorf("destroyed %v", h.clab.destroyed)
	}
	if _, err := os.Stat(filepath.Join(h.e.Home, "state.json")); !os.IsNotExist(err) {
		t.Error("verify must not write state")
	}
}

func TestVerifyVacuous(t *testing.T) {
	h := newHarness(t)
	h.ex.handler = func(_, _ string) (string, int, error) { return "inet 10.0.0.1 avg 5", 0, nil }
	err := h.e.Verify(context.Background(), h.e.Labs[0])
	if err == nil || !strings.Contains(err.Error(), "vacuous") {
		t.Fatalf("got %v", err)
	}
	if len(h.clab.destroyed) != 1 {
		t.Error("lab must be destroyed after failure")
	}
}

func TestVerifySolutionDoesNotFix(t *testing.T) {
	h := newHarness(t)
	// The ready probe (`true`) and the solution step succeed, but nothing fixes the checks.
	h.ex.handler = func(_, cmd string) (string, int, error) {
		if cmd == "true" || strings.HasPrefix(cmd, "ip addr add") {
			return "", 0, nil
		}
		return "", 1, nil
	}
	err := h.e.Verify(context.Background(), h.e.Labs[0])
	if err == nil || !strings.Contains(err.Error(), "still failing after the solution") {
		t.Fatalf("got %v", err)
	}
	if len(h.clab.destroyed) != 1 {
		t.Error("lab must be destroyed after failure")
	}
}

func TestVerifyDestroysOnCancel(t *testing.T) {
	h := newHarness(t)
	ctx, cancel := context.WithCancel(context.Background())
	h.ex.handler = func(_, cmd string) (string, int, error) {
		cancel() // SIGINT arrives during the ready probe
		return "", 1, nil
	}
	if err := h.e.Verify(ctx, h.e.Labs[0]); !errors.Is(err, context.Canceled) {
		t.Fatalf("got %v", err)
	}
	if len(h.clab.destroyed) != 1 {
		t.Errorf("destroy must run after cancel: %v", h.clab.destroyed)
	}
}

func TestStateRoundTripAndAtomicWrite(t *testing.T) {
	dir := t.TempDir()
	s := Store{Path: filepath.Join(dir, "sub", "state.json")}
	if st, err := s.Load(); err != nil || len(st.Active) != 0 {
		t.Fatalf("empty load: %v %v", st, err)
	}
	want := State{Active: map[string]*Active{"c": {Lab: "m1", Name: "mira-m1", Context: "c", Started: time.Unix(5, 0).UTC(), Hints: map[string]int{"x": 2}}}}
	if err := s.Save(want); err != nil {
		t.Fatal(err)
	}
	got, err := s.Load()
	if err != nil || got.Active["c"].Hints["x"] != 2 || got.Active["c"].Lab != "m1" || !got.Active["c"].Started.Equal(time.Unix(5, 0)) {
		t.Fatalf("round trip: %+v %v", got, err)
	}
	ents, _ := os.ReadDir(filepath.Join(dir, "sub"))
	if len(ents) != 1 {
		t.Errorf("temp files left behind: %v", ents)
	}
	if err := os.WriteFile(s.Path, []byte("{nope"), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := s.Load(); err == nil {
		t.Error("corrupt state should error")
	}
}

func TestResolveHome(t *testing.T) {
	env := func(m map[string]string) func(string) string { return func(k string) string { return m[k] } }
	cases := []struct {
		name, goos string
		env        map[string]string
		want       string
		wantErr    bool
	}{
		{"default", "linux", map[string]string{"HOME": "/home/u"}, "/home/u/.mira", false},
		{"relative", "linux", map[string]string{"HOME": "/home/u", "MIRA_HOME": "rel/x"}, "", true},
		{"colon", "linux", map[string]string{"HOME": "/home/u", "MIRA_HOME": "/home/u/a:b"}, "", true},
		{"equals home", "linux", map[string]string{"HOME": "/home/u", "MIRA_HOME": "/home/u/"}, "", true},
		{"darwin default", "darwin", map[string]string{"HOME": "/Users/u"}, "/Users/u/.mira", false},
		{"darwin under home", "darwin", map[string]string{"HOME": "/Users/u", "MIRA_HOME": "/Users/u/x/y"}, "/Users/u/x/y", false},
		{"darwin outside home", "darwin", map[string]string{"HOME": "/Users/u", "MIRA_HOME": "/tmp/m"}, "", true},
		{"darwin sibling prefix", "darwin", map[string]string{"HOME": "/Users/u", "MIRA_HOME": "/Users/uu/m"}, "", true},
		{"darwin dotdot", "darwin", map[string]string{"HOME": "/Users/u", "MIRA_HOME": "/Users/u/../v"}, "", true},
		{"linux anywhere", "linux", map[string]string{"HOME": "/home/u", "MIRA_HOME": "/srv/mira"}, "/srv/mira", false},
	}
	for _, c := range cases {
		got, err := ResolveHome(env(c.env), c.goos)
		if (err != nil) != c.wantErr || got != c.want {
			t.Errorf("%s: got %q, %v", c.name, got, err)
		}
	}
}

func TestRender(t *testing.T) {
	l := fixtureLab(t)
	rs := []Result{
		{ID: "t1-ping", Task: "t1", Desc: "h1 reaches h2", Pass: true},
		{ID: "t2-bw", Task: "t2", Desc: "bw", Reason: "no match"},
	}
	var b bytes.Buffer
	if err := WriteResults(&b, l, rs, false); err != nil {
		t.Fatal(err)
	}
	for _, want := range []string{"t1: Route", "PASS  t1-ping", "FAIL  t2-bw", "(no match)", "1 passed, 1 failed", "mira lab hint"} {
		if !strings.Contains(b.String(), want) {
			t.Errorf("missing %q in\n%s", want, b.String())
		}
	}
	b.Reset()
	_ = WriteResults(&b, l, rs, true)
	if !strings.Contains(b.String(), "\x1b[32mPASS") {
		t.Error("colour missing")
	}
	b.Reset()
	if err := WriteResultsJSON(&b, l, rs); err != nil || !strings.Contains(b.String(), `"failed": 1`) {
		t.Errorf("json: %v %s", err, b.String())
	}
	b.Reset()
	if err := WriteList(&b, []*labspec.Lab{l}, false); err != nil || !strings.Contains(b.String(), "t0-fixture") {
		t.Errorf("list: %v %s", err, b.String())
	}
	b.Reset()
	if err := WriteList(&b, []*labspec.Lab{l}, true); err != nil || !strings.Contains(b.String(), `"id": "t0-fixture"`) {
		t.Errorf("list json: %v %s", err, b.String())
	}
}

func TestNameValidationAndDirGuard(t *testing.T) {
	h := newHarness(t)
	for _, n := range []string{"../x", "..", ".", "-x", "", "a/b", "A", "x y", strings.Repeat("a", 42), "../.."} {
		if err := ValidName(n); err == nil {
			t.Errorf("ValidName(%q) accepted", n)
		}
		if _, err := h.e.safeDir(n); err == nil {
			t.Errorf("safeDir accepted %q", n)
		}
		if n == "" {
			continue // an empty --name means the default
		}
		if err := h.e.Start(context.Background(), "t0", n); err == nil {
			t.Errorf("Start accepted --name %q", n)
		}
		if _, err := h.e.safeDir(n); err == nil {
			t.Errorf("safeDir accepted %q", n)
		}
	}
	for _, n := range []string{"a", "mira-m1-lossy-roce", "mira-verify-m0-abc123", "x_1"} {
		if err := ValidName(n); err != nil {
			t.Errorf("ValidName(%q): %v", n, err)
		}
	}
	if len(h.clab.deployed) != 0 {
		t.Error("nothing should deploy with a bad name")
	}
	// A damaged state file naming a hostile lab must not reach RemoveAll.
	st := State{Active: map[string]*Active{"ctx": {Lab: "t0-fixture", Name: "../.."}}}
	if err := h.e.Store.Save(st); err != nil {
		t.Fatal(err)
	}
	if err := h.e.Stop(context.Background(), false); err == nil || !strings.Contains(err.Error(), "damaged") {
		t.Fatalf("got %v", err)
	}
	if err := h.e.Stop(context.Background(), true); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(h.e.Home); err != nil {
		t.Fatal("home must survive")
	}
}

func TestContextDirsDiffer(t *testing.T) {
	h := newHarness(t)
	o := *h.e
	o.Context = "colima-mira-amd64"
	if h.e.dir("mira-x") == o.dir("mira-x") {
		t.Error("contexts share a lab dir")
	}
	o.Context = ""
	if !strings.Contains(o.dir("x"), "/_current/") {
		t.Error(o.dir("x"))
	}
	seen := map[string]string{}
	for _, c := range []string{"", "default", "a b", "a_b", "a.b", "colima-mira"} {
		o.Context = c
		if prev, dup := seen[o.dir("x")]; dup {
			t.Errorf("contexts %q and %q collide", prev, c)
		}
		seen[o.dir("x")] = c
	}
	o.Context = "colima-mira"
	o.Context = "../evil"
	if strings.Contains(o.dir("x"), "..") {
		t.Error(o.dir("x"))
	}
}

func TestStopForceAndGoneLab(t *testing.T) {
	h := newHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0", ""); err != nil {
		t.Fatal(err)
	}
	h.clab.destroyErr = errors.New("destroy boom")
	if err := h.e.Stop(ctx, false); err == nil || !strings.Contains(err.Error(), "--force") {
		t.Fatalf("got %v", err)
	}
	if st, _ := h.e.Store.Load(); st.Active["ctx"] == nil {
		t.Fatal("state must be kept after a failed stop")
	}
	// Lab already gone (no containers): the destroy error is ignored.
	h.clab.alive = false
	if err := h.e.Stop(ctx, false); err != nil {
		t.Fatal(err)
	}
	if err := h.e.Start(ctx, "t0", ""); err != nil {
		t.Fatal(err)
	}
	if err := h.e.Stop(ctx, true); err != nil {
		t.Fatal(err)
	}
	if st, _ := h.e.Store.Load(); len(st.Active) != 0 {
		t.Error("force must clear state")
	}
	if ents, _ := os.ReadDir(h.e.dir("mira-t0-fixture")); len(ents) != 0 {
		t.Error("force must empty the dir")
	}
}

func TestSilentDestroyLeakIsCaught(t *testing.T) {
	h := newHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0", ""); err != nil {
		t.Fatal(err)
	}
	h.clab.leak = true // destroy exits 0 but leaves containers
	err := h.e.Stop(ctx, false)
	if err == nil || !strings.Contains(err.Error(), "incomplete") || h.clab.removed != 1 {
		t.Fatalf("err=%v removed=%d", err, h.clab.removed)
	}
	// Verify's cleanup must report it too.
	h.clab.leak = true
	if err := h.e.Verify(ctx, h.e.Labs[0]); err == nil || !strings.Contains(err.Error(), "incomplete") {
		t.Fatalf("verify: %v", err)
	}
}

func TestExtractRewritesTopologyName(t *testing.T) {
	h := newHarness(t)
	if err := h.e.Start(context.Background(), "t0", "my-lab"); err != nil {
		t.Fatal(err)
	}
	if got := h.clab.topoNames[0]; got != "name: my-lab" {
		t.Errorf("first topology line %q", got)
	}
}

func TestRewriteName(t *testing.T) {
	in := "# c\nname: old # x\r\ntopology:\n  name: keep\n  nodes: {}\nname: second\n"
	got, err := RewriteName([]byte(in), "new")
	if err != nil {
		t.Fatal(err)
	}
	want := "# c\nname: new\r\ntopology:\n  name: keep\n  nodes: {}\nname: second\n"
	if string(got) != want {
		t.Errorf("got %q want %q", got, want)
	}
	if _, err := RewriteName([]byte("topology:\n  name: x\n"), "n"); err == nil {
		t.Error("want error without top-level name")
	}
	if got, _ := RewriteName([]byte("name: a"), "b"); string(got) != "name: b" {
		t.Errorf("no trailing newline: %q", got)
	}
}

func TestStartDeployFailureClearsState(t *testing.T) {
	h := newHarness(t)
	h.clab.deployErr = errors.New("boom")
	_ = h.e.Start(context.Background(), "t0", "")
	if st, _ := h.e.Store.Load(); len(st.Active) != 0 {
		t.Errorf("state not rolled back: %v", st.Active)
	}
}

func TestVerifyErroredCheckIsNotAFailure(t *testing.T) {
	h := newHarness(t)
	h.ex.handler = func(_, cmd string) (string, int, error) {
		if cmd == "true" {
			return "", 0, nil
		}
		return "", -1, errors.New("timed out after 20s")
	}
	err := h.e.Verify(context.Background(), h.e.Labs[0])
	if err == nil || !strings.Contains(err.Error(), "could not run") {
		t.Fatalf("got %v", err)
	}
}

func TestHintDoesNotAdvanceOnExecError(t *testing.T) {
	h := newHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0", ""); err != nil {
		t.Fatal(err)
	}
	h.ex.handler = func(_, _ string) (string, int, error) { return "", -1, errors.New("no such container") }
	if err := h.e.Hint(ctx, ""); err == nil {
		t.Fatal("want error")
	}
	st, _ := h.e.Store.Load()
	if n := st.Active["ctx"].Hints["t1-ping"]; n != 0 {
		t.Errorf("hint level advanced to %d", n)
	}
}

func TestStateKeyNoCollision(t *testing.T) {
	if key("") == key("current") {
		t.Error("collision")
	}
}

func TestStopForceRecoversDamagedState(t *testing.T) {
	h := newHarness(t)
	for _, a := range []*Active{{Lab: "t0-fixture", Name: "../.."}, {Lab: "nope", Name: "ok-name"}} {
		if err := h.e.Store.Save(State{Active: map[string]*Active{"ctx": a, "other": {Lab: "t0-fixture", Name: "o"}}}); err != nil {
			t.Fatal(err)
		}
		if err := h.e.Stop(context.Background(), false); err == nil {
			t.Fatal("non-force stop must fail")
		}
		if err := h.e.Stop(context.Background(), true); err != nil {
			t.Fatal(err)
		}
		st, _ := h.e.Store.Load()
		if st.Active["ctx"] != nil || st.Active["other"] == nil {
			t.Fatalf("state: %v", st.Active)
		}
	}
	if _, err := os.Stat(h.e.Home); err != nil {
		t.Fatal("home must survive")
	}
}

func TestStartRefusesExistingLab(t *testing.T) {
	h := newHarness(t)
	h.clab.foreign = map[string]bool{"mine": true} // an unrelated clab lab with this name is running
	err := h.e.Start(context.Background(), "t0", "mine")
	if err == nil || !strings.Contains(err.Error(), `"mine" already exists`) || len(h.clab.deployed) != 0 {
		t.Fatalf("got %v", err)
	}
	if st, _ := h.e.Store.Load(); len(st.Active) != 0 {
		t.Error("no state may be written")
	}
}

func TestVerboseReadyProbeOneLine(t *testing.T) {
	h := newHarness(t)
	h.e.Verbose = true
	n := 0
	h.ex.handler = func(_, _ string) (string, int, error) {
		n++
		if n < 4 {
			return "", 1, nil
		}
		return "", 0, nil
	}
	if err := h.e.Start(context.Background(), "t0", ""); err != nil {
		t.Fatal(err)
	}
	if c := strings.Count(h.out.String(), "ready probe on h1"); c != 1 {
		t.Errorf("want one timing line per probe, got %d:\n%s", c, h.out.String())
	}
}

// Regression: the lab directory is bind-mounted into the containerlab container by path, and on the lab VM a path
// that was deleted and re-created can be seen empty (intermittent "topology file missing"). Emptying the
// directory in place did not help, so no path is ever reused: every start and reset extracts into a fresh run dir.
func TestEveryRunUsesAFreshDir(t *testing.T) {
	h := newHarness(t)
	ctx := context.Background()
	n := 0
	h.e.Rand = func() string { n++; return fmt.Sprintf("r%04d", n) }
	seen := map[string]bool{}
	cur := func() string {
		t.Helper()
		st, _ := h.e.Store.Load()
		a := st.Active["ctx"]
		if a == nil || a.RunID == "" {
			t.Fatalf("no run id in state: %+v", a)
		}
		d := h.e.activeDir(a)
		if _, err := os.Stat(filepath.Join(d, h.e.Labs[0].Topology)); err != nil {
			t.Fatalf("topology missing in %s: %v", d, err)
		}
		if seen[d] {
			t.Fatalf("path %s was reused", d)
		}
		seen[d] = true
		return d
	}
	for i := 0; i < 3; i++ {
		if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
			t.Fatal(err)
		}
		cur()
		if err := h.e.Stop(ctx, false); err != nil {
			t.Fatal(err)
		}
	}
	if err := h.e.Start(ctx, "t0-fixture", ""); err != nil {
		t.Fatal(err)
	}
	old := cur()
	if err := h.e.Reset(ctx); err != nil {
		t.Fatal(err)
	}
	cur()
	if _, err := os.Stat(old); err == nil {
		t.Errorf("old run dir %s must be removed after reset", old)
	}
	if err := h.e.Stop(ctx, false); err != nil {
		t.Fatal(err)
	}
	if ents, _ := os.ReadDir(h.e.dir("mira-t0-fixture")); len(ents) != 0 {
		t.Errorf("stop must remove every run dir: %v", ents)
	}
}
