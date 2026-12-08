// SPDX-License-Identifier: Apache-2.0

package mcp

import (
	"bytes"
	"context"
	"fmt"
	"io"
	"io/fs"
	"regexp"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/course"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/lab"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/labspec"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/runner"
)

// lockWait is how long a tool call waits for the engine lock before it answers "busy".
const lockWait = 10 * time.Second

// EngineBackend adapts the lab engine. Each call gets a fresh engine whose Out and Err forward every line as a
// progress notification (when the request carries a progress token) and keep the text for the tool result.
// Nothing is ever written to os.Stdout.
type EngineBackend struct {
	Labs      []*labspec.Lab
	Progress  *course.File // nil = no course progress
	NewEngine func(out io.Writer) (*lab.Engine, error)
}

var _ Backend = (*EngineBackend)(nil)

// lineWriter keeps everything written and reports each complete line to fn.
type lineWriter struct {
	mu   sync.Mutex
	buf  bytes.Buffer
	part []byte
	fn   func(string)
}

func (w *lineWriter) Write(p []byte) (int, error) {
	w.mu.Lock()
	defer w.mu.Unlock()
	w.buf.Write(p)
	w.part = append(w.part, p...)
	for {
		i := bytes.IndexByte(w.part, '\n')
		if i < 0 {
			break
		}
		if line := strings.TrimRight(string(w.part[:i]), "\r"); line != "" && w.fn != nil {
			w.fn(line)
		}
		w.part = w.part[i+1:]
	}
	return len(p), nil
}

func (w *lineWriter) String() string {
	w.mu.Lock()
	defer w.mu.Unlock()
	return strings.TrimSpace(w.buf.String())
}

// engine builds an engine for one call, with output captured in the returned writer.
func (b *EngineBackend) engine(ctx context.Context) (*lab.Engine, *lineWriter, error) {
	w := &lineWriter{fn: func(l string) { ReportProgress(ctx, l) }}
	e, err := b.NewEngine(w)
	if err != nil {
		return nil, nil, err
	}
	e.Out, e.Err = w, w
	e.Color = false
	e.LockWait = lockWait
	return e, w, nil
}

// quiet builds an engine for a call that prints nothing and needs no lock.
func (b *EngineBackend) quiet() (*lab.Engine, error) {
	e, err := b.NewEngine(io.Discard)
	if err != nil {
		return nil, err
	}
	e.Out, e.Err = io.Discard, io.Discard
	return e, nil
}

func (b *EngineBackend) StatusDoc() (*lab.StatusDoc, error) {
	e, err := b.quiet()
	if err != nil {
		return nil, err
	}
	return e.StatusDoc()
}

func (b *EngineBackend) Nodes() ([]string, error) {
	d, err := b.StatusDoc()
	if err != nil {
		return nil, err
	}
	l, err := labspec.Find(b.Labs, d.Lab)
	if err != nil {
		return nil, err
	}
	m, err := l.TopologyNodes()
	if err != nil {
		return nil, err
	}
	var out []string
	for n := range m {
		out = append(out, n)
	}
	sort.Strings(out)
	return out, nil
}

func (b *EngineBackend) GrafanaURL() (string, error) {
	d, err := b.StatusDoc()
	if err != nil {
		return "", err
	}
	if !d.Telemetry {
		return "", nil
	}
	return d.GrafanaURL, nil
}

func (b *EngineBackend) Course() (course.Map, error) {
	var p *course.Progress
	if b.Progress != nil {
		var err error
		if p, err = b.Progress.Load(); err != nil {
			return course.Map{}, err
		}
	}
	return course.BuildMap(b.Labs, p), nil
}

func withWarnings(out string, w *lineWriter) string {
	if s := w.String(); s != "" {
		if out == "" {
			return s
		}
		return out + "\n" + s
	}
	return out
}

func (b *EngineBackend) Check(ctx context.Context, task string) (string, error) {
	e, w, err := b.engine(ctx)
	if err != nil {
		return "", err
	}
	l, rs, err := e.Check(ctx, task)
	if err != nil {
		return "", err
	}
	var out bytes.Buffer
	if err := lab.WriteResults(&out, l, rs, false); err != nil {
		return "", err
	}
	return withWarnings(strings.TrimSpace(out.String()), w), nil
}

func (b *EngineBackend) HintText(ctx context.Context, check string, all bool) (string, error) {
	e, w, err := b.engine(ctx)
	if err != nil {
		return "", err
	}
	var out string
	if all {
		out, err = e.HintAllText(ctx, check)
	} else {
		out, err = e.HintText(ctx, check)
	}
	if err != nil {
		return "", err
	}
	return withWarnings(strings.TrimSpace(out), w), nil
}

func (b *EngineBackend) Exec(ctx context.Context, node string, argv []string) (string, int, error) {
	e, err := b.quiet()
	if err != nil {
		return "", -1, err
	}
	d, err := e.StatusDoc()
	if err != nil {
		return "", -1, err
	}
	// The node must exist in the lab's topology: the container name is built from it and nothing else.
	nodes, err := b.Nodes()
	if err != nil {
		return "", -1, err
	}
	if !contains(nodes, node) {
		return "", -1, fmt.Errorf("unknown node %q in lab %s", node, d.Lab)
	}
	return e.Exec.Run(ctx, runner.ContainerName(d.Name, node), ShellJoin(argv), 60*time.Second)
}

func contains(ss []string, s string) bool {
	for _, x := range ss {
		if x == s {
			return true
		}
	}
	return false
}

func (b *EngineBackend) Apply(ctx context.Context, node, cmd, task string) (string, int, error) {
	e, w, err := b.engine(ctx)
	if err != nil {
		return "", -1, err
	}
	out, exit, marked, err := e.Apply(ctx, node, cmd, task)
	if marked != "" {
		if err != nil {
			err = fmt.Errorf("%w (assisted: %s)", err, marked)
		} else {
			out += "\nassisted: " + marked
		}
	}
	return withWarnings(out, w), exit, err
}

func (b *EngineBackend) DemoFix(ctx context.Context, task string) (string, error) {
	e, w, err := b.engine(ctx)
	if err != nil {
		return "", err
	}
	out, err := e.DemoFix(ctx, task)
	return withWarnings(out, w), err
}

func (b *EngineBackend) Start(ctx context.Context, labID, name string) (string, error) {
	e, w, err := b.engine(ctx)
	if err != nil {
		return "", err
	}
	err = e.Start(ctx, labID, name)
	return w.String(), err
}

func (b *EngineBackend) Resume(ctx context.Context, labID string) (string, error) {
	e, w, err := b.engine(ctx)
	if err != nil {
		return "", err
	}
	task, err := e.Resume(ctx, labID)
	if err != nil {
		return "", err
	}
	return withWarnings(fmt.Sprintf("Resumed; the learner is at task %s.", task), w), nil
}

func (b *EngineBackend) RedoTask(ctx context.Context, task string) (string, error) {
	e, w, err := b.engine(ctx)
	if err != nil {
		return "", err
	}
	err = e.RedoTask(ctx, task)
	return w.String(), err
}

func (b *EngineBackend) Reset(ctx context.Context) (string, error) {
	e, w, err := b.engine(ctx)
	if err != nil {
		return "", err
	}
	err = e.Reset(ctx)
	return w.String(), err
}

func (b *EngineBackend) Stop(ctx context.Context) (string, error) {
	e, w, err := b.engine(ctx)
	if err != nil {
		return "", err
	}
	err = e.Stop(ctx, false)
	return w.String(), err
}

// LabInfo returns one part of a lab: readme | tasks | teacher | real-vs-modelled.
func (b *EngineBackend) LabInfo(id, part string) (string, error) {
	l, err := labspec.Find(b.Labs, id)
	if err != nil {
		return "", err
	}
	switch part {
	case "readme":
		data, err := fs.ReadFile(l.FS, "README.md")
		if err != nil {
			return "", fmt.Errorf("lab %s has no README", l.ID)
		}
		return string(data), nil
	case "tasks":
		var d *lab.StatusDoc
		if b.NewEngine != nil {
			if doc, err := b.StatusDoc(); err == nil && doc.Lab == l.ID {
				d = doc
			}
		}
		var p *course.Progress
		if d == nil && b.Progress != nil {
			p, _ = b.Progress.Load()
		}
		return tasksText(l, d, p), nil
	case "teacher":
		data, err := fs.ReadFile(l.FS, labspec.TeacherFile)
		if err != nil {
			return "", fmt.Errorf("lab %s has no teacher notes yet", l.ID)
		}
		return string(data), nil
	case "real-vs-modelled":
		data, err := fs.ReadFile(l.FS, "README.md")
		if err == nil {
			if s, ok := RealVsModelled(string(data)); ok {
				return s, nil
			}
		}
		return "", fmt.Errorf("lab %s has no real-vs-modelled section", l.ID)
	}
	return "", fmt.Errorf("unknown part %q (use readme, tasks, teacher or real-vs-modelled)", part)
}

// tasksText lists a lab's tasks and checks with their status: the last results and hints of the active lab d, else
// the remembered course progress p, else "not running".
func tasksText(l *labspec.Lab, d *lab.StatusDoc, p *course.Progress) string {
	var sb strings.Builder
	fmt.Fprintf(&sb, "# %s: %s\n", l.ID, l.Title)
	live := map[string]lab.CheckDoc{}
	var lp *course.LabProgress
	switch {
	case d != nil:
		fmt.Fprintf(&sb, "\nStatus: running as %s; current task: %s.\n", d.Name, orNone(d.CurrentTask))
		for _, t := range d.Tasks {
			for _, c := range t.Checks {
				live[c.ID] = c
			}
		}
	case p != nil && p.Labs[l.ID] != nil:
		lp = p.Labs[l.ID]
		fmt.Fprintf(&sb, "\nStatus: not running; remembered progress (%s), current task: %s.\n", lp.Status, orNone(lp.CurrentTask))
	default:
		sb.WriteString("\nStatus: not running.\n")
	}
	for _, t := range l.Tasks {
		fmt.Fprintf(&sb, "\n## %s: %s\n", t.ID, t.Title)
		for _, c := range l.Checks {
			if c.Task != t.ID {
				continue
			}
			fmt.Fprintf(&sb, "- %s: %s", c.ID, c.Desc)
			switch cd, ok := live[c.ID]; {
			case d != nil && ok:
				fmt.Fprintf(&sb, " [%s", cd.Result)
				if cd.Reason != "" && cd.Result != lab.ResultPass {
					fmt.Fprintf(&sb, ": %s", cd.Reason)
				}
				fmt.Fprintf(&sb, "] (hints %d/%d)\n", cd.Hints, cd.HintsTotal)
			case lp != nil && lp.Checks[c.ID] != nil:
				cp := lp.Checks[c.ID]
				state := "not passed"
				if cp.Passed != nil {
					state = "passed"
					if cp.By != "" {
						state += " by " + string(cp.By)
					}
				}
				fmt.Fprintf(&sb, " [%s] (hints %d/%d)\n", state, cp.Hints, len(c.Hints))
			default:
				fmt.Fprintf(&sb, " [not run] (hints 0/%d)\n", len(c.Hints))
			}
		}
	}
	return sb.String()
}

func orNone(s string) string {
	if s == "" {
		return "none"
	}
	return s
}

var headingRe = regexp.MustCompile(`^(#{1,6})\s+(.*?)\s*#*\s*$`)

// RealVsModelled returns the README section whose heading contains both "real" and "modelled" (case-insensitive),
// up to the next heading of the same or a higher level. Headings inside code fences do not count.
func RealVsModelled(md string) (string, bool) {
	var out []string
	level, in, fence := 0, false, false
	for _, line := range strings.Split(md, "\n") {
		if strings.HasPrefix(strings.TrimSpace(line), "```") {
			fence = !fence
		}
		if !fence {
			if m := headingRe.FindStringSubmatch(line); m != nil {
				if in && len(m[1]) <= level {
					break
				}
				h := strings.ToLower(m[2])
				if !in && strings.Contains(h, "real") && strings.Contains(h, "modelled") {
					in, level = true, len(m[1])
				}
			}
		}
		if in {
			out = append(out, line)
		}
	}
	if !in {
		return "", false
	}
	return strings.TrimSpace(strings.Join(out, "\n")) + "\n", true
}
