// SPDX-License-Identifier: Apache-2.0

package labspec

import (
	"io/fs"
	"os"
	"strings"
	"testing"
	"testing/fstest"

	"github.com/mirastacklabs-ai/clab-mira-rdma/labs"
)

// fixture loads testdata/labs into a MapFS so tests can mutate it.
func fixture(t *testing.T) fstest.MapFS {
	t.Helper()
	m := fstest.MapFS{}
	root := os.DirFS("testdata/labs")
	err := fs.WalkDir(root, ".", func(p string, d fs.DirEntry, err error) error {
		if err != nil || d.IsDir() {
			return err
		}
		data, err := fs.ReadFile(root, p)
		m[p] = &fstest.MapFile{Data: data}
		return err
	})
	if err != nil {
		t.Fatal(err)
	}
	return m
}

func TestLoadFixture(t *testing.T) {
	m := fixture(t)
	m["notalab/readme.txt"] = &fstest.MapFile{Data: []byte("x")}
	m["stray.txt"] = &fstest.MapFile{}
	ls, err := Load(m)
	if err != nil {
		t.Fatal(err)
	}
	if len(ls) != 1 || ls[0].ID != "t0-fixture" {
		t.Fatalf("labs = %v", ls)
	}
	l := ls[0]
	if l.Checks[0].Timeout.Std().Seconds() != 20 || l.Checks[1].Timeout.Std().Seconds() != 30 {
		t.Errorf("timeouts: %v %v", l.Checks[0].Timeout, l.Checks[1].Timeout)
	}
	if l.Ready.Timeout.Std().Seconds() != 30 {
		t.Errorf("ready timeout %v", l.Ready.Timeout)
	}
	if l.Checks[2].Expect.Number.Op != ">" {
		t.Errorf("number: %+v", l.Checks[2].Expect.Number)
	}
}

func TestFind(t *testing.T) {
	ls, err := Load(fixture(t))
	if err != nil {
		t.Fatal(err)
	}
	for _, n := range []string{"t0-fixture", "T0", "t0", "T0-FIXTURE"} {
		if l, err := Find(ls, n); err != nil || l.ID != "t0-fixture" {
			t.Errorf("Find(%q) = %v, %v", n, l, err)
		}
	}
	if _, err := Find(ls, "m9"); err == nil || !strings.Contains(err.Error(), "t0-fixture") {
		t.Errorf("want error naming available labs, got %v", err)
	}
}

func TestValidationErrors(t *testing.T) {
	cases := []struct {
		name, want string
		mutate     func(m fstest.MapFS, y string) string // returns the new lab.yaml
	}{
		{"dup check", "duplicated", func(_ fstest.MapFS, y string) string { return strings.Replace(y, "id: t1-addr", "id: t1-ping", 1) }},
		{"unknown task", `unknown task "t9"`, func(_ fstest.MapFS, y string) string { return strings.Replace(y, "task: t2", "task: t9", 1) }},
		{"unknown node", `node "h9"`, func(_ fstest.MapFS, y string) string { return strings.Replace(y, "node: h2", "node: h9", 1) }},
		{"bad solution node", "solution step 1", func(_ fstest.MapFS, y string) string {
			return strings.Replace(y, "{node: h1, cmd: \"ip addr add", "{node: h9, cmd: \"ip addr add", 1)
		}},
		{"bad regex", "expect.regex", func(_ fstest.MapFS, y string) string { return strings.Replace(y, `'inet 10\.0\.0\.1'`, `'(['`, 1) }},
		{"no capture group", "capture group", func(_ fstest.MapFS, y string) string { return strings.Replace(y, "avg ([0-9.]+)", "avg [0-9.]+", 1) }},
		{"bad op", "op", func(_ fstest.MapFS, y string) string { return strings.Replace(y, `op: ">"`, `op: "!="`, 1) }},
		{"two expects", "exactly one", func(_ fstest.MapFS, y string) string {
			return strings.Replace(y, "expect: {exit: 0}", "expect: {exit: 0, regex: x}", 1)
		}},
		{"no hints", "at least one hint", func(_ fstest.MapFS, y string) string {
			return strings.Replace(y, `hints: ["add an address"]`, "hints: []", 1)
		}},
		{"bad duration", "invalid duration", func(_ fstest.MapFS, y string) string { return strings.Replace(y, "timeout: 20s", "timeout: soon", 1) }},
		{"unknown field", "field bogus", func(_ fstest.MapFS, y string) string { return y + "bogus: 1\n" }},
		{"no readme", "missing README.md", func(m fstest.MapFS, y string) string { delete(m, "t0-fixture/README.md"); return y }},
		{"no solution.md", "missing solution.md", func(m fstest.MapFS, y string) string { delete(m, "t0-fixture/solution.md"); return y }},
		{"no heading", "What's real vs modelled", func(m fstest.MapFS, y string) string {
			m["t0-fixture/README.md"] = &fstest.MapFile{Data: []byte("# x\n")}
			return y
		}},
		{"no topology file", "topology", func(m fstest.MapFS, y string) string { delete(m, "t0-fixture/t0-fixture.clab.yml"); return y }},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			m := fixture(t)
			y := c.mutate(m, string(m["t0-fixture/lab.yaml"].Data))
			m["t0-fixture/lab.yaml"] = &fstest.MapFile{Data: []byte(y)}
			_, err := Load(m)
			if err == nil || !strings.Contains(err.Error(), c.want) {
				t.Fatalf("want error containing %q, got %v", c.want, err)
			}
		})
	}
}

func TestIDMustMatchDir(t *testing.T) {
	m := fixture(t)
	m["other/lab.yaml"] = m["t0-fixture/lab.yaml"]
	if _, err := Load(m); err == nil || !strings.Contains(err.Error(), "directory name") {
		t.Fatalf("got %v", err)
	}
}

// TestEmbeddedLabs validates the real labs; it asserts as soon as any lab is embedded.
func TestEmbeddedLabs(t *testing.T) {
	ls, err := Load(labs.FS)
	if err != nil {
		t.Fatal(err)
	}
	if len(ls) == 0 {
		t.Skip("no labs embedded yet")
	}
	for _, l := range ls {
		if len(l.Checks) == 0 || len(l.Solution) == 0 {
			t.Errorf("%s: needs checks and a solution", l.ID)
		}
	}
}

func TestTelemetryField(t *testing.T) {
	m := fixture(t)
	ls, err := Load(m)
	if err != nil {
		t.Fatal(err)
	}
	if !ls[0].TelemetryEnabled() {
		t.Error("telemetry should default to enabled")
	}
	for p, f := range m {
		if strings.HasSuffix(p, "/lab.yaml") {
			m[p] = &fstest.MapFile{Data: append([]byte("telemetry: false\n"), f.Data...)}
		}
	}
	ls, err = Load(m)
	if err != nil {
		t.Fatal(err)
	}
	if ls[0].TelemetryEnabled() {
		t.Error("telemetry: false not honoured")
	}
}

// TestM9OptsOutOfTelemetry: M9 has no exporters, so `mira lab start` must not inject VictoriaMetrics and Grafana.
func TestM9OptsOutOfTelemetry(t *testing.T) {
	ls, err := Load(labs.FS)
	if err != nil {
		t.Fatal(err)
	}
	l, err := Find(ls, "m9")
	if err != nil {
		t.Fatal(err)
	}
	if l.TelemetryEnabled() {
		t.Error("m9 must set telemetry: false")
	}
}

// withLab returns the fixture with lab.yaml edited by f.
func withLab(t *testing.T, f func(y string) string) fstest.MapFS {
	t.Helper()
	m := fixture(t)
	m["t0-fixture/lab.yaml"] = &fstest.MapFile{Data: []byte(f(string(m["t0-fixture/lab.yaml"].Data)))}
	return m
}

func solutionYAML(y, sol string) string {
	return y[:strings.Index(y, "solution:")] + "solution:\n" + sol
}

func wantLoadErr(t *testing.T, m fstest.MapFS, want string) {
	t.Helper()
	if _, err := Load(m); err == nil || !strings.Contains(err.Error(), want) {
		t.Fatalf("want error containing %q, got %v", want, err)
	}
}

func TestStepTaskTagsAllOrNone(t *testing.T) {
	m := withLab(t, func(y string) string {
		return solutionYAML(y, "  - {node: h1, task: t1, cmd: \"true\"}\n  - {node: h1, cmd: \"true\"}\n")
	})
	wantLoadErr(t, m, "solution step 2: task is required once any step has one")
}

func TestStepTaskUnknown(t *testing.T) {
	m := withLab(t, func(y string) string { return solutionYAML(y, "  - {node: h1, task: t9, cmd: \"true\"}\n") })
	wantLoadErr(t, m, `solution step 1: unknown task "t9"`)
}

func TestStepTasksInOrder(t *testing.T) {
	m := withLab(t, func(y string) string {
		return solutionYAML(y, "  - {node: h1, task: t2, cmd: \"true\"}\n  - {node: h1, task: t1, cmd: \"true\"}\n")
	})
	wantLoadErr(t, m, "solution step 2: task t1 comes after task t2")
}

func TestStepsForTasks(t *testing.T) {
	m := withLab(t, func(y string) string {
		return solutionYAML(y, "  - {node: h1, task: t1, cmd: \"a\"}\n  - {node: h1, task: t1, cmd: \"b\"}\n  - {node: h2, task: t2, cmd: \"c\"}\n")
	})
	ls, err := Load(m)
	if err != nil {
		t.Fatal(err)
	}
	got := ls[0].StepsForTasks([]string{"t1"})
	if len(got) != 2 || got[0].Cmd != "a" || got[1].Cmd != "b" {
		t.Fatalf("steps = %+v", got)
	}
	if b := ls[0].TasksBefore("t2"); len(b) != 1 || b[0] != "t1" {
		t.Fatalf("TasksBefore(t2) = %v", b)
	}
	if b := ls[0].TasksBefore("t1"); len(b) != 0 {
		t.Fatalf("TasksBefore(t1) = %v", b)
	}
}

func TestValidateCourseCycle(t *testing.T) {
	labs := []*Lab{{Manifest: Manifest{ID: "m-a", Requires: []string{"m-b"}}}, {Manifest: Manifest{ID: "m-b", Requires: []string{"m-a"}}}}
	if err := ValidateCourse(labs); err == nil || !strings.Contains(err.Error(), "cycle") {
		t.Fatalf("got %v", err)
	}
}

func TestValidateCourseUnknown(t *testing.T) {
	labs := []*Lab{{Manifest: Manifest{ID: "m-a", Requires: []string{"nope"}}}}
	err := ValidateCourse(labs)
	if err == nil || err.Error() != `lab m-a requires unknown lab "nope"` {
		t.Fatalf("got %v", err)
	}
}

func TestTeacherFileRequiredWhenPresentHeadings(t *testing.T) {
	m := fixture(t)
	m["t0-fixture/teacher.md"] = &fstest.MapFile{Data: []byte("## Concepts by task\n## Checks\n## Sim pitfalls\n## If stuck\n")}
	wantLoadErr(t, m, "## Learning goals")
	m["t0-fixture/teacher.md"] = &fstest.MapFile{Data: []byte("## Learning goals\n## Concepts by task\n## Checks\n## Sim pitfalls\n## If stuck\n")}
	if _, err := Load(m); err != nil {
		t.Fatal(err)
	}
}

func TestCurriculumLabNeedsTeacherNotes(t *testing.T) {
	m := fixture(t)
	y := string(m["t0-fixture/lab.yaml"].Data)
	m["t0-fixture/lab.yaml"] = &fstest.MapFile{Data: []byte(strings.Replace(y, "module: T0", "module: M3", 1))}
	wantLoadErr(t, m, "missing teacher.md (required for curriculum labs)")
	m["t0-fixture/teacher.md"] = &fstest.MapFile{Data: []byte("## Learning goals\n## Concepts by task\n## Checks\n## Sim pitfalls\n## If stuck\n")}
	if _, err := Load(m); err != nil {
		t.Fatal(err)
	}
}

func TestEmbeddedLabsHaveTeacherNotes(t *testing.T) {
	ls, err := Load(labs.FS)
	if err != nil {
		t.Fatal(err)
	}
	n := 0
	for _, l := range ls {
		if !strings.HasPrefix(l.Module, "M") {
			continue
		}
		n++
		if _, err := fs.Stat(l.FS, TeacherFile); err != nil {
			t.Errorf("%s: missing %s", l.ID, TeacherFile)
		}
	}
	if n == 0 {
		t.Skip("no curriculum labs embedded")
	}
}
