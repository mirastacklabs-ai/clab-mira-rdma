// SPDX-License-Identifier: Apache-2.0

package lab

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"net/http"
	"os"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"time"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/course"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/labspec"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/runner"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/telemetry"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/topodash"
)

const (
	probeTimeout     = 10 * time.Second
	probeInterval    = 2 * time.Second
	defaultStepLimit = 120 * time.Second
	cleanupLimit     = 3 * time.Minute
	leakCheckLimit   = time.Minute
)

// ErrBusy is returned when another operation holds the engine lock for longer than Engine.LockWait.
var ErrBusy = errors.New("another lab operation is in progress")

// Engine runs lab commands. Everything it touches outside the filesystem is injected.
type Engine struct {
	Labs    []*labspec.Lab
	Exec    runner.Exec
	Clab    runner.Clab
	Store   Store
	Home    string // $MIRA_HOME; labs are extracted to Home/labs/<name>
	Context string // docker context ("" = current)
	Out     io.Writer
	Color   bool
	Verbose bool // print per-phase and per-step durations (verify)

	// Telemetry configures the optional vm and grafana nodes. The zero value (disabled) is what verify uses: only
	// Start reads Enabled, and verify never injects (D66).
	Telemetry TelemetryConfig

	// Progress is the course progress file (nil = disabled). Verify never uses it.
	Progress *course.File
	// LockWait bounds how long an operation waits for the engine lock (0 = wait forever); then it fails with ErrBusy.
	LockWait time.Duration
	Err      io.Writer // warnings; nil = os.Stderr
	warned   bool      // a progress warning was already printed

	Now     func() time.Time
	Sleep   func(time.Duration)
	Rand    func() string            // unique suffix for verify lab names
	Confirm func(prompt string) bool // used by solution --apply
}

// TelemetryConfig controls telemetry injection (plan P5, D66).
type TelemetryConfig struct {
	Enabled    bool                // set by `lab start` unless --no-telemetry
	Dashboards fs.FS               // embedded dashboard JSON files; may be nil
	Generate   telemetry.Generator // extra generated dashboards (the Topology dashboard); may be nil
	Getenv     func(string) string
	Health     func(ctx context.Context, url string) error // default: GET <url>/api/health must return 200
}

const grafanaWait = 60 * time.Second

func (c TelemetryConfig) health(ctx context.Context, url string) error {
	if c.Health != nil {
		return c.Health(ctx, url)
	}
	rctx, cancel := context.WithTimeout(ctx, 3*time.Second)
	defer cancel()
	req, err := http.NewRequestWithContext(rctx, http.MethodGet, url+"/api/health", nil)
	if err != nil {
		return err
	}
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		return err
	}
	_ = resp.Body.Close()
	if resp.StatusCode != http.StatusOK {
		return fmt.Errorf("grafana health: %s", resp.Status)
	}
	return nil
}

// inject adds the telemetry nodes and files to the extracted lab in dir.
func (e *Engine) inject(l *labspec.Lab, name, dir string) (telemetry.Result, error) {
	getenv := e.Telemetry.Getenv
	if getenv == nil {
		getenv = func(string) string { return "" }
	}
	speed := runner.PortSpeed(e.Context, getenv)
	gen := e.Telemetry.Generate
	if gen == nil {
		gen = func(topo []byte) (map[string][]byte, error) {
			mbps, err := strconv.Atoi(speed)
			if err != nil {
				return nil, fmt.Errorf("MIRA_PORT_SPEED %q is not a number", speed)
			}
			ann, err := os.ReadFile(filepath.Join(dir, l.Topology+".annotations.json"))
			if err != nil && !errors.Is(err, fs.ErrNotExist) {
				return nil, err
			}
			b, err := topodash.Generate(topodash.Options{Lab: name, PortSpeed: mbps, Topology: topo, Annotations: ann})
			if err != nil {
				return nil, err
			}
			return map[string][]byte{"topology.json": b}, nil
		}
	}
	return telemetry.Inject(telemetry.Options{Dir: dir, Topology: l.Topology, Lab: name, Context: e.Context,
		Getenv: e.Telemetry.Getenv, Dashboards: e.Telemetry.Dashboards, Generate: gen, PortSpeed: speed})
}

// announceGrafana polls Grafana for up to a minute and prints its URL, or a warning. It never fails the start.
func (e *Engine) announceGrafana(ctx context.Context, url string) {
	deadline := e.Now().Add(grafanaWait)
	for {
		err := e.Telemetry.health(ctx, url)
		if err == nil {
			e.printf("Grafana: %s\n", url)
			return
		}
		if ctx.Err() != nil || !e.Now().Before(deadline) {
			e.printf("warning: Grafana did not answer at %s within %s (%v); the lab itself is fine\n", url, grafanaWait, err)
			return
		}
		e.Sleep(2 * time.Second)
	}
}

// ResolveHome returns $MIRA_HOME or ~/.mira. It must be absolute, free of ':' (docker -v syntax) and not $HOME
// itself. On darwin it must lie under $HOME, the only tree Colima shares with the VM.
func ResolveHome(getenv func(string) string, goos string) (string, error) {
	user := getenv("HOME")
	home := getenv("MIRA_HOME")
	if home == "" {
		if user == "" {
			return "", errors.New("cannot determine home directory: set MIRA_HOME")
		}
		home = filepath.Join(user, ".mira")
	}
	if !filepath.IsAbs(home) {
		return "", fmt.Errorf("MIRA_HOME %q must be an absolute path", home)
	}
	home = filepath.Clean(home)
	switch {
	case strings.Contains(home, ":"):
		return "", fmt.Errorf("MIRA_HOME %q must not contain ':'", home)
	case user != "" && home == filepath.Clean(user):
		return "", fmt.Errorf("MIRA_HOME must not be $HOME itself (%s): use a subdirectory", home)
	}
	if goos == "darwin" {
		if rel, err := filepath.Rel(filepath.Clean(user), home); user == "" || err != nil || rel == ".." || strings.HasPrefix(rel, "../") {
			return "", fmt.Errorf("MIRA_HOME %q must be under $HOME (%s): Colima only mounts $HOME into the lab VM", home, user)
		}
	}
	return home, nil
}

var validName = regexp.MustCompile(`^[a-z0-9][a-z0-9_-]{0,40}$`)

// ValidName reports whether name is usable as a containerlab name and lab directory name.
func ValidName(name string) error {
	if !validName.MatchString(name) {
		return fmt.Errorf("invalid lab name %q: use lowercase letters, digits, '_' and '-' (max 41 characters, not starting with '-' or '_')", name)
	}
	return nil
}

var unsafeCtx = regexp.MustCompile(`[^A-Za-z0-9_-]`)

// ctxDir is the per-docker-context directory under Home/labs. It is collision-free: the sanitized context name plus
// a short hash of the exact name, so "a b" and "a_b" differ. The current context ("") is "_current".
func (e *Engine) ctxDir() string {
	if e.Context == "" {
		return "_current"
	}
	sum := sha256.Sum256([]byte(e.Context))
	return unsafeCtx.ReplaceAllString(e.Context, "_") + "-" + hex.EncodeToString(sum[:3])
}

// dir returns Home/labs/<context>/<name> for a name that already passed ValidName.
func (e *Engine) dir(name string) string { return filepath.Join(e.Home, "labs", e.ctxDir(), name) }

// safeDir validates name and proves the directory is exactly one clean component below Home/labs/<context>.
// Every RemoveAll goes through it.
func (e *Engine) safeDir(name string) (string, error) {
	if err := ValidName(name); err != nil {
		return "", err
	}
	d := e.dir(name)
	rel, err := filepath.Rel(filepath.Join(e.Home, "labs", e.ctxDir()), d)
	if err != nil || rel != name || filepath.Base(d) != name {
		return "", fmt.Errorf("refusing unsafe lab directory %q", d)
	}
	return d, nil
}

// runDir returns the directory of one run of a lab: <lab dir>/<runID>. Every start and reset extracts into a
// fresh run directory and a path is never reused after it was deleted: containerlab runs through
// `docker -v dir:dir` on the lab VM, which reaches the Mac home over a shared mount, and that mount can keep a
// stale (negative) entry for a path that was deleted and re-created, so the bind mount came up empty
// ("topology file missing"). An empty runID (verify, or a state file from before run ids) is the lab dir itself.
func (e *Engine) runDir(name, runID string) (string, error) {
	base, err := e.safeDir(name)
	if err != nil || runID == "" {
		return base, err
	}
	if ValidName(runID) != nil {
		return "", fmt.Errorf("refusing unsafe run id %q", runID)
	}
	return filepath.Join(base, runID), nil
}

// activeDir is where the active lab's files live.
func (e *Engine) activeDir(a *Active) string {
	d, err := e.runDir(a.Name, a.RunID)
	if err != nil {
		return e.dir(a.Name)
	}
	return d
}

// emptyDir removes everything inside dir but keeps dir itself.
func emptyDir(dir string) error {
	ents, err := os.ReadDir(dir)
	if err != nil {
		if os.IsNotExist(err) {
			return nil
		}
		return err
	}
	for _, en := range ents {
		if err := os.RemoveAll(filepath.Join(dir, en.Name())); err != nil {
			return err
		}
	}
	return nil
}

// extract writes a fresh copy of the lab files into the run directory (created if missing).
func (e *Engine) extract(l *labspec.Lab, name, runID string) (string, error) {
	dst, err := e.runDir(name, runID)
	if err != nil {
		return "", err
	}
	err = os.MkdirAll(dst, 0o755)
	if err == nil {
		err = emptyDir(dst)
	}
	if err == nil {
		err = fs.WalkDir(l.FS, ".", func(p string, d fs.DirEntry, err error) error {
			if err != nil {
				return err
			}
			target := filepath.Join(dst, filepath.FromSlash(p))
			if d.IsDir() {
				return os.MkdirAll(target, 0o755)
			}
			data, err := fs.ReadFile(l.FS, p)
			if err != nil {
				return err
			}
			return os.WriteFile(target, data, 0o644)
		})
	}
	if err == nil {
		err = setTopologyName(filepath.Join(dst, l.Topology), name)
	}
	if err != nil {
		return "", fmt.Errorf("extract %s: %w", l.ID, err)
	}
	return dst, nil
}

var nameLine = regexp.MustCompile(`^name:.*$`)

// RewriteName sets the top-level `name:` of a containerlab topology to name, leaving all other bytes untouched.
// containerlab destroy ignores --name and finds a lab by this key, so it must equal the clab name.
func RewriteName(data []byte, name string) ([]byte, error) {
	lines := strings.SplitAfter(string(data), "\n")
	for i, ln := range lines {
		body := strings.TrimRight(ln, "\r\n")
		if nameLine.MatchString(body) {
			lines[i] = "name: " + name + ln[len(body):]
			return []byte(strings.Join(lines, "")), nil
		}
	}
	return nil, errors.New("topology has no top-level `name:` line")
}

func setTopologyName(path, name string) error {
	data, err := os.ReadFile(path)
	if err != nil {
		return err
	}
	out, err := RewriteName(data, name)
	if err != nil {
		return fmt.Errorf("%s: %w", filepath.Base(path), err)
	}
	return os.WriteFile(path, out, 0o644)
}

// destroy tears the lab down even when ctx is cancelled (SIGINT) and removes its directory. A lab that is already
// gone (no containers left) counts as destroyed.
func (e *Engine) destroy(ctx context.Context, l *labspec.Lab, name, runID string) error {
	dir, err := e.runDir(name, runID)
	if err != nil {
		return err
	}
	cctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), cleanupLimit)
	defer cancel()
	if _, err := os.Stat(filepath.Join(dir, l.Topology)); err != nil {
		if _, err := e.extract(l, name, runID); err != nil {
			return err
		}
	}
	derr := e.Clab.Destroy(cctx, dir, l.Topology, name)
	cancel()
	// The leak check gets its own budget: a destroy that used up cctx must not starve it.
	cctx, cancel = context.WithTimeout(context.WithoutCancel(ctx), leakCheckLimit)
	defer cancel()
	// containerlab may report success without destroying anything, so look at what is really left.
	cs, cerr := e.Clab.Containers(cctx, name)
	if cerr != nil {
		return errors.Join(derr, cerr)
	}
	if len(cs) > 0 {
		names := make([]string, len(cs))
		for i, c := range cs {
			names[i] = c.Name
		}
		rerr := e.Clab.Remove(cctx, names)
		return errors.Join(fmt.Errorf("destroy was incomplete; force-removed leftover containers %s", strings.Join(names, ", ")), derr, rerr)
	}
	// Remove every run directory of this lab, now that nothing uses them.
	base, err := e.safeDir(name)
	if err != nil {
		return err
	}
	return emptyDir(base)
}

// injectOrFallback injects telemetry into the extracted lab in dir. A failure is a warning, not an error: the
// pristine lab is extracted again and the lab continues without telemetry (the returned result is nil).
func (e *Engine) injectOrFallback(l *labspec.Lab, name, runID, dir string) (*telemetry.Result, string, error) {
	res, err := e.inject(l, name, dir)
	if err == nil {
		for _, w := range res.Warnings {
			e.printf("warning: telemetry: %s\n", w)
		}
		return &res, dir, nil
	}
	e.printf("warning: telemetry setup failed (%v); continuing without telemetry\n", err)
	dir, err = e.extract(l, name, runID) // drop any partial edit of the topology
	return nil, dir, err
}

// deploy re-extracts the lab and deploys it. With withTelemetry it injects the telemetry nodes; the result is nil
// when telemetry is off or its setup failed (the lab is then deployed without it).
func (e *Engine) deploy(ctx context.Context, l *labspec.Lab, name, runID string, withTelemetry bool) (*telemetry.Result, error) {
	dir, err := e.extract(l, name, runID)
	if err != nil {
		return nil, err
	}
	var res *telemetry.Result
	if withTelemetry {
		if res, dir, err = e.injectOrFallback(l, name, runID, dir); err != nil {
			return nil, err
		}
	}
	if err := e.Clab.Deploy(ctx, dir, l.Topology, name); err != nil {
		return res, err
	}
	return res, e.waitReady(ctx, l, name)
}

// waitReady retries every probe until it exits 0 or the ready timeout passes.
func (e *Engine) waitReady(ctx context.Context, l *labspec.Lab, name string) error {
	deadline := e.Now().Add(l.Ready.Timeout.Std())
	for _, p := range l.Ready.Probes {
		done := e.phase("ready probe on " + p.Node)
		for {
			_, exit, err := e.Exec.Run(ctx, runner.ContainerName(name, p.Node), p.Cmd, probeTimeout)
			if err == nil && exit == 0 {
				break
			}
			if ctx.Err() != nil {
				return ctx.Err()
			}
			if !e.Now().Before(deadline) {
				return fmt.Errorf("lab not ready after %s: probe %q on %s keeps failing", l.Ready.Timeout.Std(), p.Cmd, p.Node)
			}
			e.Sleep(probeInterval)
		}
		done()
	}
	return nil
}

// ErrNoActiveLab is returned when the docker context has no active lab.
var ErrNoActiveLab = errors.New("no active lab in this docker context; run `mira lab start <lab>`")

// LearnerError is an error whose message is written for the learner (safe to show in the panel).
type LearnerError struct{ Msg string }

func (e *LearnerError) Error() string { return e.Msg }

func learnerf(format string, a ...any) error { return &LearnerError{Msg: fmt.Sprintf(format, a...)} }

// active returns the stored state and the active lab of the current context.
func (e *Engine) active() (State, *Active, *labspec.Lab, error) {
	st, err := e.Store.Load()
	if err != nil {
		return st, nil, nil, err
	}
	a := st.Active[key(e.Context)]
	if a == nil {
		return st, nil, nil, ErrNoActiveLab
	}
	if err := ValidName(a.Name); err != nil {
		return st, nil, nil, fmt.Errorf("state file %s is damaged: %w", e.Store.Path, err)
	}
	l, err := labspec.Find(e.Labs, a.Lab)
	return st, a, l, err
}

// Start extracts and deploys a lab, waits until it is ready and records it as active.
func (e *Engine) Start(ctx context.Context, labName, nameOverride string) error {
	l, err := labspec.Find(e.Labs, labName)
	if err != nil {
		return err
	}
	name := nameOverride
	if name == "" {
		name = "mira-" + l.ID
	}
	if err := ValidName(name); err != nil {
		return err
	}
	unlock, err := e.lock(ctx)
	if err != nil {
		return err
	}
	defer unlock()
	st, err := e.Store.Load()
	if err != nil {
		return err
	}
	if a := st.Active[key(e.Context)]; a != nil {
		return fmt.Errorf("lab %s is already active in this docker context; run `mira lab stop` first", a.Lab)
	}
	if cs, err := e.Clab.Containers(ctx, name); err != nil {
		return err
	} else if len(cs) > 0 {
		return fmt.Errorf("a containerlab lab named %q already exists; choose another --name or remove it", name)
	}
	e.noteRecommended(l)
	e.noteUpdated(l)
	// Record the lab before deploying so `mira lab stop` can always find (and clean up) a half-started lab.
	act := &Active{Lab: l.ID, Name: name, Context: e.Context, Started: e.Now(), RunID: e.Rand(), Hints: map[string]int{}}
	st.Active[key(e.Context)] = act
	if err := e.Store.Save(st); err != nil {
		return err
	}
	e.updateProgress(l, func(p *course.Progress) { p.Touch(l, e.Now()); p.AdoptDigest(l) })
	e.printf("Deploying %s as %q (this can take a minute)...\n", l.ID, name)
	dir, err := e.extract(l, name, act.RunID)
	if err == nil && e.Telemetry.Enabled && l.TelemetryEnabled() {
		var res *telemetry.Result
		if res, dir, err = e.injectOrFallback(l, name, act.RunID, dir); err == nil && res != nil {
			act.Telemetry, act.GrafanaURL = true, res.URL
			err = e.Store.Save(st)
		}
	}
	if err == nil {
		err = e.Clab.Deploy(ctx, dir, l.Topology, name)
	}
	if err != nil {
		if derr := e.destroy(ctx, l, name, act.RunID); derr != nil {
			return fmt.Errorf("%w (cleanup also failed: %v; run `mira lab stop --force`)", err, derr)
		}
		delete(st.Active, key(e.Context))
		if serr := e.Store.Save(st); serr != nil {
			return fmt.Errorf("%w (and the state file could not be updated: %v)", err, serr)
		}
		return err
	}
	if err := e.waitReady(ctx, l, name); err != nil {
		return fmt.Errorf("%w; inspect it, or run `mira lab reset` / `mira lab stop`", err)
	}
	e.printf("\nLab %s is up. Task sheet: %s\n", l.ID, filepath.Join(dir, "README.md"))
	if act.Telemetry {
		e.announceGrafana(ctx, act.GrafanaURL)
	}
	e.printf("\nNext: mira lab check | hint | solution | reset | stop\n")
	return nil
}

// Status prints the active lab and its containers.
func (e *Engine) Status(ctx context.Context) error {
	_, a, l, err := e.active()
	if err != nil {
		return err
	}
	cs, err := e.Clab.Containers(ctx, a.Name)
	if err != nil {
		return err
	}
	e.printf("Lab:      %s (%s)\nName:     %s\nContext:  %s\nStarted:  %s\nTask sheet: %s\n\n",
		l.ID, l.Title, a.Name, orCurrent(a.Context), a.Started.Format(time.RFC3339), filepath.Join(e.activeDir(a), "README.md"))
	if len(cs) == 0 {
		e.println("No containers found; the lab may have been removed. Run `mira lab stop`, then start it again.")
	}
	for _, c := range cs {
		e.printf("%-40s %s\n", c.Name, c.State)
	}
	return nil
}

func orCurrent(c string) string {
	if c == "" {
		return "(current)"
	}
	return c
}

// Check runs the active lab's checks, optionally only those of one task.
func (e *Engine) Check(ctx context.Context, task string) (*labspec.Lab, []Result, error) {
	_, a, l, err := e.active()
	if err != nil {
		return nil, nil, err
	}
	var keep func(labspec.Check) bool
	if task != "" {
		if !hasTask(l, task) {
			return l, nil, fmt.Errorf("lab %s has no task %q", l.ID, task)
		}
		keep = func(c labspec.Check) bool { return c.Task == task }
	}
	name, started := a.Name, a.Started
	rs := e.runChecks(ctx, l, name, keep)
	// A cancelled run (Ctrl-C, panel shutdown) holds "context canceled" failures: never record those.
	if ctx.Err() == nil {
		if err := e.recordResults(ctx, l, name, started, rs); err != nil {
			e.warnf("warning: could not record check results: %v\n", err)
		}
	}
	return l, rs, nil
}

func checkByID(l *labspec.Lab, id string) *labspec.Check {
	for i := range l.Checks {
		if l.Checks[i].ID == id {
			return &l.Checks[i]
		}
	}
	return nil
}

func hasCheck(l *labspec.Lab, id string) bool { return checkByID(l, id) != nil }

func hasTask(l *labspec.Lab, id string) bool {
	for _, t := range l.Tasks {
		if t.ID == id {
			return true
		}
	}
	return false
}

// Hint reveals the next hint of the first failing check (or of checkID).
func (e *Engine) Hint(ctx context.Context, checkID string) error { return e.hint(ctx, checkID, false) }

// HintAll reveals every hint of the first failing check (or of checkID) and records them all as revealed.
func (e *Engine) HintAll(ctx context.Context, checkID string) error {
	return e.hint(ctx, checkID, true)
}

func (e *Engine) hint(ctx context.Context, checkID string, all bool) error {
	unlock, err := e.lock(ctx)
	if err != nil {
		return err
	}
	defer unlock()
	st, a, l, err := e.active()
	if err != nil {
		return err
	}
	if checkID != "" && !hasCheck(l, checkID) {
		return fmt.Errorf("lab %s has no check %q", l.ID, checkID)
	}
	rs := e.runChecks(ctx, l, a.Name, func(c labspec.Check) bool { return checkID == "" || c.ID == checkID })
	if ctx.Err() == nil {
		a.setResults(rs, e.Now()) // saved below, or by the next save of this command
	}
	var target *labspec.Check
	for _, r := range rs {
		if !r.Pass {
			if r.Errored {
				return fmt.Errorf("check %s could not run (%s); fix that first (is the lab healthy? try `mira lab status`)", r.ID, r.Reason)
			}
			target = checkByID(l, r.ID)
			break
		}
	}
	if target == nil {
		if checkID != "" {
			e.printf("Check %s passes; no hint needed.\n", checkID)
		} else {
			e.println("All checks pass; no hint needed.")
		}
		return e.Store.Save(st)
	}
	n := max(a.Hints[target.ID], 0)
	if all && len(target.Hints) > 0 {
		e.printf("%s (%s): all %d hints\n", target.ID, target.Desc, len(target.Hints))
		for i, h := range target.Hints {
			e.printf("  hint %d/%d: %s\n", i+1, len(target.Hints), h)
		}
		if a.Hints == nil {
			a.Hints = map[string]int{}
		}
		a.Hints[target.ID] = len(target.Hints)
		e.updateProgress(l, func(p *course.Progress) { p.RecordHint(l, target.ID, len(target.Hints), e.Now()) })
		return e.Store.Save(st)
	}
	if n >= len(target.Hints) {
		e.printf("%s: no more hints. Last hint (%d/%d): %s\n", target.ID, len(target.Hints), len(target.Hints), target.Hints[len(target.Hints)-1])
		return e.Store.Save(st)
	}
	e.printf("%s (%s): hint %d/%d\n  %s\n", target.ID, target.Desc, n+1, len(target.Hints), target.Hints[n])
	if a.Hints == nil {
		a.Hints = map[string]int{}
	}
	a.Hints[target.ID] = n + 1
	e.updateProgress(l, func(p *course.Progress) { p.RecordHint(l, target.ID, n+1, e.Now()) })
	return e.Store.Save(st)
}

// Reset destroys the active lab and deploys a fresh copy; hint levels are cleared.
func (e *Engine) Reset(ctx context.Context) error {
	unlock, err := e.lock(ctx)
	if err != nil {
		return err
	}
	defer unlock()
	st, a, l, err := e.active()
	if err != nil {
		return err
	}
	e.printf("Resetting %s...\n", l.ID)
	if err := e.destroy(ctx, l, a.Name, a.RunID); err != nil {
		return err
	}
	a.RunID = e.Rand()
	a.Hints = map[string]int{}
	a.Results = nil
	a.Demo = nil // the course record keeps the demonstration windows until the task is redone
	a.Replaying = false
	a.ReplayedTasks = nil
	a.Started = e.Now()
	e.updateProgress(l, func(p *course.Progress) { p.Touch(l, e.Now()) })
	if err := e.Store.Save(st); err != nil {
		return err
	}
	res, err := e.deploy(ctx, l, a.Name, a.RunID, a.Telemetry)
	if res != nil {
		a.Telemetry, a.GrafanaURL = true, res.URL
	} else if a.Telemetry {
		a.Telemetry, a.GrafanaURL = false, ""
	}
	if serr := e.Store.Save(st); serr != nil && err == nil {
		err = serr
	}
	if err != nil {
		return err
	}
	e.printf("Lab %s is back to its starting state.\n", l.ID)
	if a.Telemetry {
		e.announceGrafana(ctx, a.GrafanaURL)
	}
	return nil
}

// Solution prints solution.md, or with apply runs the solution steps after confirmation. Either way the answer key
// was used: every hint of every check counts as revealed, and with apply every task is marked assisted (its
// demonstration window opens before the steps run), so the lab's checks never record as the learner's own work.
func (e *Engine) Solution(ctx context.Context, apply, yes bool) error {
	if !apply {
		_, _, l, err := e.active()
		if err != nil {
			return err
		}
		data, err := fs.ReadFile(l.FS, "solution.md")
		if err != nil {
			return err
		}
		if err := e.revealAllHints(ctx, l); err != nil {
			return err
		}
		_, err = e.Out.Write(data)
		return err
	}
	_, _, l, err := e.active()
	if err != nil {
		return err
	}
	e.printf("This runs %d solution steps on %s:\n", len(l.Solution), l.ID)
	for _, s := range l.Solution {
		e.printf("  [%s] %s\n", s.Node, s.Cmd)
	}
	if !yes && !e.Confirm("Apply them? [y/N] ") {
		return errors.New("aborted")
	}
	unlock, err := e.lock(ctx)
	if err != nil {
		return err
	}
	st, a, l, err := e.active()
	if err != nil {
		unlock()
		return err
	}
	for _, t := range allTaskKeys(l) {
		e.markAssisted(l, a, t)
	}
	err = e.Store.Save(st)
	name := a.Name
	unlock()
	if err != nil {
		return err
	}
	return e.applySolution(ctx, l, name)
}

// allTaskKeys lists the task ids of the lab, plus "" when some check has no task.
func allTaskKeys(l *labspec.Lab) []string {
	var ts []string
	for _, t := range l.Tasks {
		ts = append(ts, t.ID)
	}
	for _, c := range l.Checks {
		if c.Task == "" {
			return append(ts, "")
		}
	}
	return ts
}

// revealAllHints records every hint of every check of the lab as revealed in the course record (progress only).
func (e *Engine) revealAllHints(ctx context.Context, l *labspec.Lab) error {
	unlock, err := e.lock(ctx)
	if err != nil {
		return err
	}
	defer unlock()
	e.updateProgress(l, func(p *course.Progress) {
		for _, c := range l.Checks {
			if len(c.Hints) > 0 {
				p.RecordHint(l, c.ID, len(c.Hints), e.Now())
			}
		}
	})
	return nil
}

func (e *Engine) applySolution(ctx context.Context, l *labspec.Lab, name string) error {
	return e.applySteps(ctx, l, name, l.Solution)
}

// applySteps runs the given solution steps in order on the lab named name.
func (e *Engine) applySteps(ctx context.Context, _ *labspec.Lab, name string, steps []labspec.Step) error {
	_, err := e.runSteps(ctx, name, steps)
	return err
}

// runSteps is applySteps that also returns what the steps printed.
func (e *Engine) runSteps(ctx context.Context, name string, steps []labspec.Step) (string, error) {
	var all strings.Builder
	for i, s := range steps {
		limit := s.Timeout.Std()
		if limit == 0 {
			limit = defaultStepLimit
		}
		done := e.phase(fmt.Sprintf("solution step %d [%s]", i+1, s.Node))
		out, exit, err := e.Exec.Run(ctx, runner.ContainerName(name, s.Node), s.Cmd, limit)
		done()
		fmt.Fprintf(&all, "[%s] %s\n%s", s.Node, s.Cmd, out)
		if out != "" && !strings.HasSuffix(out, "\n") {
			all.WriteString("\n")
		}
		if err == nil && exit != 0 {
			err = fmt.Errorf("exit %d: %s", exit, strings.TrimSpace(out))
		}
		if err != nil {
			return all.String(), fmt.Errorf("solution step %d [%s] %s: %w", i+1, s.Node, s.Cmd, err)
		}
	}
	return all.String(), nil
}

// Stop destroys the active lab, removes its files and clears the state. With force the state and files are
// cleared even if the destroy fails.
func (e *Engine) Stop(ctx context.Context, force bool) error {
	unlock, err := e.lock(ctx)
	if err != nil {
		return err
	}
	defer unlock()
	st, a, l, err := e.active()
	if err != nil {
		if !force {
			return err
		}
		return e.forgetActive(a, err)
	}
	if err := e.destroy(ctx, l, a.Name, a.RunID); err != nil {
		if !force {
			return fmt.Errorf("%w; run `mira lab stop --force` to clear the state anyway", err)
		}
		e.printf("warning: destroy failed (%v); clearing state anyway\n", err)
		if dir, derr := e.safeDir(a.Name); derr == nil {
			_ = emptyDir(dir)
		}
	}
	if t := unfinishedTask(l, a); t != "" {
		e.printf("%s is unfinished; resume restarts it from the beginning.\n", t)
	}
	e.updateProgress(l, func(p *course.Progress) { p.Touch(l, e.Now()) })
	delete(st.Active, key(e.Context))
	if err := e.Store.Save(st); err != nil {
		return err
	}
	e.printf("Lab %s stopped.\n", l.ID)
	return nil
}

// forgetActive is `stop --force` on a damaged state: drop this context's record and its directory (when the name is safe).
func (e *Engine) forgetActive(a *Active, cause error) error {
	st, err := e.Store.Load()
	if err != nil {
		return err
	}
	e.printf("warning: %v; clearing this context's state anyway\n", cause)
	if a != nil {
		if dir, derr := e.safeDir(a.Name); derr == nil {
			_ = emptyDir(dir)
		}
	}
	delete(st.Active, key(e.Context))
	return e.Store.Save(st)
}

// Verify is the gate: deploy under a unique name, require at least one failing check before the solution and all
// passing after it, and destroy the lab on exit (including after cancellation). It never touches the state file.
func (e *Engine) Verify(ctx context.Context, l *labspec.Lab) (err error) {
	name := fmt.Sprintf("mira-verify-%s-%s", l.ID, e.Rand())
	if err := ValidName(name); err != nil {
		return err
	}
	defer func() {
		done := e.phase("destroy")
		derr := e.destroy(ctx, l, name, "")
		if derr == nil { // the name is unique to this run, so the directory can go
			if d, serr := e.safeDir(name); serr == nil {
				_ = os.RemoveAll(d)
			}
		}
		done()
		if derr != nil {
			err = errors.Join(err, fmt.Errorf("cleanup: %w", derr))
		}
	}()
	dir, err := e.extract(l, name, "")
	if err != nil {
		return err
	}
	done := e.phase("deploy")
	err = e.Clab.Deploy(ctx, dir, l.Topology, name)
	done()
	if err != nil {
		return err
	}
	done = e.phase("ready (all probes)")
	err = e.waitReady(ctx, l, name)
	done()
	if err != nil {
		return err
	}
	done = e.phase("checks before solution")
	rs := e.runChecks(ctx, l, name, nil)
	done()
	if ctx.Err() != nil {
		return ctx.Err()
	}
	var failing []string
	for _, r := range rs {
		switch {
		case r.Errored:
			return fmt.Errorf("check %s could not run before the solution: %s", r.ID, r.Reason)
		case !r.Pass:
			failing = append(failing, r.ID)
		}
	}
	if len(failing) == 0 {
		return errors.New("every check already passes before the solution (checks are vacuous)")
	}
	e.printf("  before solution, failing as expected: %s\n", strings.Join(failing, ", "))
	if l.HasTaskSteps() {
		for _, t := range l.Tasks {
			if err := e.applySteps(ctx, l, name, l.StepsForTasks([]string{t.ID})); err != nil {
				return err
			}
			rs := e.runChecks(ctx, l, name, func(c labspec.Check) bool { return c.Task == t.ID })
			if ctx.Err() != nil {
				return ctx.Err()
			}
			if !AllPass(rs) {
				return fmt.Errorf("task %s: checks failing after its steps: %s", t.ID, failures(rs))
			}
		}
	} else if err := e.applySolution(ctx, l, name); err != nil {
		return err
	}
	done = e.phase("checks after solution")
	rs = e.runChecks(ctx, l, name, nil)
	done()
	if !AllPass(rs) {
		return fmt.Errorf("checks still failing after the solution: %s", failures(rs))
	}
	return nil
}

// failures lists the failing results as "id (reason); ...".
func failures(rs []Result) string {
	var bad []string
	for _, r := range rs {
		if !r.Pass {
			bad = append(bad, fmt.Sprintf("%s (%s)", r.ID, r.Reason))
		}
	}
	return strings.Join(bad, "; ")
}

// Console output is best effort: a closed stdout must not turn a successful lab action into a failure.
func (e *Engine) printf(format string, a ...any) { _, _ = fmt.Fprintf(e.Out, format, a...) }
func (e *Engine) println(s string)               { _, _ = fmt.Fprintln(e.Out, s) }

// phase returns a func that, when called, prints how long the phase took (only with Verbose).
func (e *Engine) phase(label string) func() {
	start := e.Now()
	return func() {
		if e.Verbose {
			e.printf("  [%7.1fs] %s\n", e.Now().Sub(start).Seconds(), label)
		}
	}
}
