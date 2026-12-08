// SPDX-License-Identifier: Apache-2.0

// Package labspec defines the lab manifest (lab.yaml), loads labs from an fs.FS and validates them.
package labspec

import (
	"bytes"
	"errors"
	"fmt"
	"io/fs"
	"regexp"
	"sort"
	"strings"
	"time"

	"gopkg.in/yaml.v3"
)

// TeacherFile is the per-lab tutor guide (required for curriculum labs, modules M*); when present it needs the TeacherHeadings.
const TeacherFile = "teacher.md"

// TeacherHeadings are the level-2 headings a teacher.md must contain.
var TeacherHeadings = []string{"## Learning goals", "## Concepts by task", "## Checks", "## Sim pitfalls", "## If stuck"}

const (
	defaultCheckTimeout = 30 * time.Second
	defaultReadyTimeout = 120 * time.Second
)

// Duration is a time.Duration written as a Go duration string ("20s", "2m") in YAML.
type Duration time.Duration

// UnmarshalYAML parses a duration string.
func (d *Duration) UnmarshalYAML(n *yaml.Node) error {
	var s string
	if err := n.Decode(&s); err != nil {
		return err
	}
	v, err := time.ParseDuration(s)
	if err != nil {
		return fmt.Errorf("line %d: invalid duration %q (use e.g. 20s, 2m)", n.Line, s)
	}
	*d = Duration(v)
	return nil
}

// Std returns the value as a time.Duration.
func (d Duration) Std() time.Duration { return time.Duration(d) }

// Manifest is the content of lab.yaml.
type Manifest struct {
	ID       string `yaml:"id" json:"id"`
	Module   string `yaml:"module" json:"module"`
	Title    string `yaml:"title" json:"title"`
	Summary  string `yaml:"summary" json:"summary"`
	Topology string `yaml:"topology" json:"-"`
	// Requires lists lab ids that should be done first. Advisory: nothing refuses to start because of it.
	Requires []string `yaml:"requires" json:"requires,omitempty"`
	// Telemetry false opts the lab out of the VictoriaMetrics/Grafana injection of `mira lab start` (no exporters to
	// scrape, e.g. M9). Absent means true.
	Telemetry *bool   `yaml:"telemetry" json:"-"`
	Ready     Ready   `yaml:"ready" json:"-"`
	Tasks     []Task  `yaml:"tasks" json:"-"`
	Checks    []Check `yaml:"checks" json:"-"`
	Solution  []Step  `yaml:"solution" json:"-"`
}

// Ready lists probes that must all pass before `start` returns.
type Ready struct {
	Timeout Duration `yaml:"timeout"`
	Probes  []Probe  `yaml:"probes"`
}

// Probe is a command run on a node; exit 0 means ready.
type Probe struct {
	Node string `yaml:"node"`
	Cmd  string `yaml:"cmd"`
}

// Task groups checks.
type Task struct {
	ID    string `yaml:"id"`
	Title string `yaml:"title"`
}

// Check is one graded assertion.
type Check struct {
	ID      string   `yaml:"id"`
	Task    string   `yaml:"task"`
	Desc    string   `yaml:"desc"`
	Node    string   `yaml:"node"`
	Cmd     string   `yaml:"cmd"`
	Timeout Duration `yaml:"timeout"`
	Expect  Expect   `yaml:"expect"`
	Hints   []string `yaml:"hints"`
}

// Expect is exactly one of Exit, Regex or Number. Only Exit looks at the exit status; Regex and Number match
// stdout and deliberately ignore it (a command may exit non-zero yet print the value; derive values in shell).
type Expect struct {
	Exit   *int    `yaml:"exit"`
	Regex  string  `yaml:"regex"`
	Number *Number `yaml:"number"`
}

// Number extracts the first capture group of Regex as a float and compares it with Value using Op.
type Number struct {
	Regex string  `yaml:"regex"`
	Op    string  `yaml:"op"`
	Value float64 `yaml:"value"`
}

// Step is one solution command.
type Step struct {
	Task    string   `yaml:"task"`
	Node    string   `yaml:"node"`
	Cmd     string   `yaml:"cmd"`
	Timeout Duration `yaml:"timeout"`
}

// Lab is a manifest together with its files (FS is rooted at the lab directory).
type Lab struct {
	Manifest
	FS fs.FS
}

// TelemetryEnabled reports whether `mira lab start` may inject the telemetry nodes (default true).
func (m *Manifest) TelemetryEnabled() bool { return m.Telemetry == nil || *m.Telemetry }

// Alias returns the lowercase module name ("m1"), which `mira lab` accepts in place of the id.
func (l *Lab) Alias() string { return strings.ToLower(l.Module) }

// Ops are the comparison operators allowed in a number expectation.
var Ops = map[string]func(a, b float64) bool{
	">":  func(a, b float64) bool { return a > b },
	">=": func(a, b float64) bool { return a >= b },
	"<":  func(a, b float64) bool { return a < b },
	"<=": func(a, b float64) bool { return a <= b },
	"==": func(a, b float64) bool { return a == b },
}

// Load reads and validates every top-level directory of fsys that contains a lab.yaml, sorted by id.
func Load(fsys fs.FS) ([]*Lab, error) {
	entries, err := fs.ReadDir(fsys, ".")
	if err != nil {
		return nil, err
	}
	var labs []*Lab
	var errs []error
	for _, e := range entries {
		if !e.IsDir() {
			continue
		}
		sub, err := fs.Sub(fsys, e.Name())
		if err != nil {
			return nil, err
		}
		data, err := fs.ReadFile(sub, "lab.yaml")
		if err != nil {
			continue // not a lab
		}
		l, err := parse(data, sub)
		if err == nil {
			err = l.Validate(e.Name())
		}
		if err != nil {
			errs = append(errs, fmt.Errorf("%s: %w", e.Name(), err))
			continue
		}
		labs = append(labs, l)
	}
	if len(errs) > 0 {
		return nil, errors.Join(errs...)
	}
	sort.Slice(labs, func(i, j int) bool { return labs[i].ID < labs[j].ID })
	if err := ValidateCourse(labs); err != nil {
		return nil, err
	}
	return labs, nil
}

func parse(data []byte, fsys fs.FS) (*Lab, error) {
	dec := yaml.NewDecoder(bytes.NewReader(data))
	dec.KnownFields(true)
	l := &Lab{FS: fsys}
	if err := dec.Decode(&l.Manifest); err != nil {
		return nil, fmt.Errorf("lab.yaml: %w", err)
	}
	if l.Ready.Timeout == 0 {
		l.Ready.Timeout = Duration(defaultReadyTimeout)
	}
	for i := range l.Checks {
		if l.Checks[i].Timeout == 0 {
			l.Checks[i].Timeout = Duration(defaultCheckTimeout)
		}
	}
	return l, nil
}

// Find returns the lab whose id or module alias equals name (case-insensitive).
func Find(labs []*Lab, name string) (*Lab, error) {
	n := strings.ToLower(name)
	var ids []string
	for _, l := range labs {
		if strings.ToLower(l.ID) == n || l.Alias() == n {
			return l, nil
		}
		ids = append(ids, l.ID)
	}
	return nil, fmt.Errorf("unknown lab %q (available: %s); see `mira lab list`", name, strings.Join(ids, ", "))
}

var realVsModelled = regexp.MustCompile(`(?mi)^#+\s*what.s real vs\.? modelled`)

// Validate checks the manifest rules. dir is the directory name, which must equal the lab id.
func (l *Lab) Validate(dir string) error {
	var errs []error
	bad := func(format string, a ...any) { errs = append(errs, fmt.Errorf(format, a...)) }

	if l.ID != dir {
		bad("id %q must equal the directory name %q", l.ID, dir)
	}
	for name, v := range map[string]string{"module": l.Module, "title": l.Title, "summary": l.Summary, "topology": l.Topology} {
		if v == "" {
			bad("%s is required", name)
		}
	}
	for _, f := range []string{"README.md", "solution.md"} {
		if _, err := fs.Stat(l.FS, f); err != nil {
			bad("missing %s", f)
		}
	}
	if data, err := fs.ReadFile(l.FS, "README.md"); err == nil && !realVsModelled.Match(data) {
		bad(`README.md needs a "What's real vs modelled" heading`)
	}

	nodes, err := topologyNodes(l.FS, l.Topology)
	if err != nil {
		bad("%v", err)
	}
	node := func(where, n string) {
		if nodes != nil && !nodes[n] {
			bad("%s: node %q is not in the topology", where, n)
		}
	}

	tasks := map[string]bool{}
	for _, t := range l.Tasks {
		if t.ID == "" || tasks[t.ID] {
			bad("task id %q is empty or duplicated", t.ID)
		}
		tasks[t.ID] = true
	}
	for i, p := range l.Ready.Probes {
		node(fmt.Sprintf("ready probe %d", i+1), p.Node)
	}
	seen := map[string]bool{}
	for _, c := range l.Checks {
		if c.ID == "" || seen[c.ID] {
			bad("check id %q is empty or duplicated", c.ID)
		}
		seen[c.ID] = true
		where := "check " + c.ID
		if !tasks[c.Task] {
			bad("%s: unknown task %q", where, c.Task)
		}
		node(where, c.Node)
		if c.Cmd == "" {
			bad("%s: cmd is required", where)
		}
		if len(c.Hints) == 0 {
			bad("%s: needs at least one hint", where)
		}
		if err := c.Expect.validate(); err != nil {
			bad("%s: %v", where, err)
		}
	}
	taskIdx := map[string]int{}
	for i, t := range l.Tasks {
		taskIdx[t.ID] = i
	}
	tagged := false
	for _, s := range l.Solution {
		if s.Task != "" {
			tagged = true
		}
	}
	maxIdx, maxID := -1, ""
	for i, s := range l.Solution {
		where := fmt.Sprintf("solution step %d", i+1)
		node(where, s.Node)
		if s.Cmd == "" {
			bad("%s: cmd is required", where)
		}
		if !tagged {
			continue
		}
		if s.Task == "" {
			bad("%s: task is required once any step has one", where)
			continue
		}
		idx, ok := taskIdx[s.Task]
		switch {
		case !ok:
			bad("%s: unknown task %q", where, s.Task)
		case idx < maxIdx:
			bad("%s: task %s comes after task %s", where, s.Task, maxID)
		default:
			maxIdx, maxID = idx, s.Task
		}
	}
	data, terr := fs.ReadFile(l.FS, TeacherFile)
	if terr != nil && strings.HasPrefix(l.Module, "M") {
		bad("missing %s (required for curriculum labs)", TeacherFile)
	}
	if terr == nil {
		for _, h := range TeacherHeadings {
			if !regexp.MustCompile(`(?m)^` + regexp.QuoteMeta(h) + `\s*$`).Match(data) {
				bad("%s needs a %q heading", TeacherFile, h)
			}
		}
	}
	return errors.Join(errs...)
}

// StepsForTasks returns the solution steps whose Task is in ids, in file order.
func (l *Lab) StepsForTasks(ids []string) []Step {
	want := map[string]bool{}
	for _, id := range ids {
		want[id] = true
	}
	var out []Step
	for _, s := range l.Solution {
		if want[s.Task] {
			out = append(out, s)
		}
	}
	return out
}

// TasksBefore returns the ids of the tasks that come before id, in Tasks order (all of them if id is unknown).
func (l *Lab) TasksBefore(id string) []string {
	var out []string
	for _, t := range l.Tasks {
		if t.ID == id {
			break
		}
		out = append(out, t.ID)
	}
	return out
}

// ValidateCourse checks that every requires id names a lab in labs and that requires has no cycle.
func ValidateCourse(labs []*Lab) error {
	byID := map[string]*Lab{}
	for _, l := range labs {
		byID[l.ID] = l
	}
	var errs []error
	for _, l := range labs {
		for _, r := range l.Requires {
			if byID[r] == nil {
				errs = append(errs, fmt.Errorf("lab %s requires unknown lab %q", l.ID, r))
			}
		}
	}
	if len(errs) > 0 {
		return errors.Join(errs...)
	}
	state := map[string]int{} // 1 visiting, 2 done
	var visit func(id string, path []string) error
	visit = func(id string, path []string) error {
		switch state[id] {
		case 1:
			return fmt.Errorf("requires cycle: %s", strings.Join(append(path, id), " -> "))
		case 2:
			return nil
		}
		state[id] = 1
		for _, r := range byID[id].Requires {
			if err := visit(r, append(path, id)); err != nil {
				return err
			}
		}
		state[id] = 2
		return nil
	}
	for _, l := range labs {
		if err := visit(l.ID, nil); err != nil {
			return err
		}
	}
	return nil
}

func (e Expect) validate() error {
	n := 0
	if e.Exit != nil {
		n++
	}
	if e.Regex != "" {
		n++
		if _, err := regexp.Compile(e.Regex); err != nil {
			return fmt.Errorf("expect.regex: %w", err)
		}
	}
	if e.Number != nil {
		n++
		re, err := regexp.Compile(e.Number.Regex)
		switch {
		case err != nil:
			return fmt.Errorf("expect.number.regex: %w", err)
		case re.NumSubexp() < 1:
			return errors.New("expect.number.regex needs a capture group")
		}
		if Ops[e.Number.Op] == nil {
			return fmt.Errorf("expect.number.op %q invalid (use > >= < <= ==)", e.Number.Op)
		}
	}
	if n != 1 {
		return errors.New("expect needs exactly one of exit, regex, number")
	}
	return nil
}

// TopologyNodes returns the node names of the lab's containerlab topology.
func (l *Lab) TopologyNodes() (map[string]bool, error) { return topologyNodes(l.FS, l.Topology) }

// topologyNodes returns the node names of a containerlab topology file.
func topologyNodes(fsys fs.FS, file string) (map[string]bool, error) {
	data, err := fs.ReadFile(fsys, file)
	if err != nil {
		return nil, fmt.Errorf("topology %q: %w", file, err)
	}
	var t struct {
		Topology struct {
			Nodes map[string]yaml.Node `yaml:"nodes"`
		} `yaml:"topology"`
	}
	if err := yaml.Unmarshal(data, &t); err != nil {
		return nil, fmt.Errorf("topology %q: %w", file, err)
	}
	nodes := map[string]bool{}
	for n := range t.Topology.Nodes {
		nodes[n] = true
	}
	return nodes, nil
}

// HasTaskSteps reports whether any solution step is tagged with a task.
func (l *Lab) HasTaskSteps() bool {
	for _, s := range l.Solution {
		if s.Task != "" {
			return true
		}
	}
	return false
}
