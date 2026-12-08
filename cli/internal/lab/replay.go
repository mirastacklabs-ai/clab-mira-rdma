// SPDX-License-Identifier: Apache-2.0

package lab

import (
	"context"
	"errors"
	"fmt"
	"slices"
	"strings"
	"time"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/course"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/labspec"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/runner"
)

func noTaskSteps(l *labspec.Lab) error {
	return learnerf("lab %s has no task-tagged solution steps", l.ID)
}

// landingTask is the task a resume lands on: the recorded current task if the lab still has it, else the first
// task with an unpassed check, else "" (everything passed).
func landingTask(l *labspec.Lab, lp *course.LabProgress) string {
	if lp == nil {
		if len(l.Tasks) > 0 {
			return l.Tasks[0].ID
		}
		return ""
	}
	if lp.CurrentTask != "" && hasTask(l, lp.CurrentTask) {
		return lp.CurrentTask
	}
	for _, t := range l.Tasks {
		for _, c := range l.Checks {
			if c.Task != t.ID {
				continue
			}
			if ck := lp.Checks[c.ID]; ck == nil || ck.Passed == nil {
				return t.ID
			}
		}
	}
	return ""
}

// Resume starts a lab (the most recent in-progress one when labID is empty) and replays the solution steps of the
// tasks before the current one, so the learner lands on it. It returns that task.
func (e *Engine) Resume(ctx context.Context, labID string) (string, error) {
	if e.Progress == nil {
		return "", learnerf("course progress is disabled; nothing to resume")
	}
	unlock, err := e.lock(ctx)
	if err != nil {
		return "", err
	}
	st, err := e.Store.Load()
	var p *course.Progress
	if err == nil {
		if a := st.Active[key(e.Context)]; a != nil {
			err = learnerf("lab %s is already active in this docker context; run `mira lab stop` first", a.Lab)
		}
	}
	if err == nil {
		p, err = e.Progress.Load()
	}
	unlock()
	if err != nil {
		return "", err
	}
	if labID == "" {
		for _, l := range e.Labs {
			lp := p.Labs[l.ID]
			if lp == nil || lp.Status != course.InProgress {
				continue
			}
			if labID == "" || lp.LastActive.After(p.Labs[labID].LastActive) {
				labID = l.ID
			}
		}
		if labID == "" {
			return "", learnerf("no lab in progress; start one with mira lab start <lab>")
		}
	}
	l, err := labspec.Find(e.Labs, labID)
	if err != nil {
		return "", err
	}
	target := landingTask(l, p.Labs[l.ID])
	before := l.TasksBefore(target)
	if len(before) > 0 && !l.HasTaskSteps() {
		return "", noTaskSteps(l)
	}
	if err := e.Start(ctx, l.ID, ""); err != nil {
		return "", err
	}
	if err := e.seedHints(ctx, l, p.Labs[l.ID]); err != nil {
		return "", err
	}
	if len(before) == 0 {
		return target, nil
	}
	if err := e.replay(ctx, l, before); err != nil {
		return "", err
	}
	return target, nil
}

// seedHints raises the per-instance hint counters of the active lab to what the course record says was revealed, so
// next_hint continues where the learner left off and the counters agree with the record.
func (e *Engine) seedHints(ctx context.Context, l *labspec.Lab, lp *course.LabProgress) error {
	if lp == nil {
		return nil
	}
	unlock, err := e.lock(ctx)
	if err != nil {
		return err
	}
	defer unlock()
	st, a, _, err := e.active()
	if err != nil {
		return err
	}
	if a.Hints == nil {
		a.Hints = map[string]int{}
	}
	for _, c := range l.Checks {
		if cp := lp.Checks[c.ID]; cp != nil && cp.Hints > a.Hints[c.ID] {
			a.Hints[c.ID] = min(cp.Hints, len(c.Hints))
		}
	}
	return e.Store.Save(st)
}

// RedoTask resets the active lab, replays the tasks before task and clears the assisted and replayed marks of task.
func (e *Engine) RedoTask(ctx context.Context, task string) error {
	_, _, l, err := e.active()
	if err != nil {
		return err
	}
	if !hasTask(l, task) {
		return fmt.Errorf("lab %s has no task %q", l.ID, task)
	}
	if !l.HasTaskSteps() {
		return noTaskSteps(l)
	}
	if err := e.Reset(ctx); err != nil {
		return err
	}
	if before := l.TasksBefore(task); len(before) > 0 {
		if err := e.replay(ctx, l, before); err != nil {
			return err
		}
	}
	unlock, err := e.lock(ctx)
	if err != nil {
		return err
	}
	defer unlock()
	st, a, _, err := e.active()
	if err != nil {
		return err
	}
	delete(a.Demo, task)
	e.updateProgress(l, func(p *course.Progress) { p.ClearTask(l, task) })
	return e.Store.Save(st)
}

// replay replays the steps of tasks one by one on the active lab and checks each task afterwards. Replaying is set
// in state meanwhile. Marks are written (as replayed) only when the run was not cancelled.
func (e *Engine) replay(ctx context.Context, l *labspec.Lab, tasks []string) error {
	name, started, err := e.setReplaying(ctx, true)
	if err != nil {
		return err
	}
	var rs []Result
	var rerr error
	for _, t := range tasks {
		// The task counts as replayed from before its first step runs, so a failed or cancelled run cannot leave
		// solution config in place that a later pass would record as the learner's.
		if rerr = e.markReplayedTask(ctx, name, started, t); rerr != nil {
			break
		}
		if rerr = e.applySteps(ctx, l, name, l.StepsForTasks([]string{t})); rerr != nil {
			break
		}
		got := e.runChecks(ctx, l, name, func(c labspec.Check) bool { return c.Task == t })
		rs = append(rs, got...)
		if ctx.Err() != nil {
			break
		}
		for _, r := range got {
			if !r.Pass {
				rerr = learnerf("resume stopped: check %s failed after replaying %s: %s", r.ID, t, r.Reason)
				break
			}
		}
		if rerr != nil {
			break
		}
	}
	if ctx.Err() != nil {
		rerr = ctx.Err()
		rs = nil
	}
	// The final write runs even after cancellation: Replaying must never stay set.
	if ferr := e.finishReplay(context.WithoutCancel(ctx), l, name, started, rs); ferr != nil && rerr == nil {
		rerr = ferr
	}
	return rerr
}

func (e *Engine) setReplaying(ctx context.Context, on bool) (string, time.Time, error) {
	unlock, err := e.lock(ctx)
	if err != nil {
		return "", time.Time{}, err
	}
	defer unlock()
	st, a, _, err := e.active()
	if err != nil {
		return "", time.Time{}, err
	}
	a.Replaying = on
	return a.Name, a.Started, e.Store.Save(st)
}

// markReplayedTask adds task to the replayed set of the instance (name, started) before its steps run.
func (e *Engine) markReplayedTask(ctx context.Context, name string, started time.Time, task string) error {
	unlock, err := e.lock(ctx)
	if err != nil {
		return err
	}
	defer unlock()
	st, a, _, err := e.active()
	if err != nil {
		return err
	}
	if a.Name != name || !a.Started.Equal(started) {
		return learnerf("the lab was reset or restarted during the replay; run it again")
	}
	if a.ReplayedTasks == nil {
		a.ReplayedTasks = map[string]bool{}
	}
	a.ReplayedTasks[task] = true
	return e.Store.Save(st)
}

// finishReplay records rs as replayed passes, then clears Replaying.
func (e *Engine) finishReplay(ctx context.Context, l *labspec.Lab, name string, started time.Time, rs []Result) error {
	unlock, err := e.lock(ctx)
	if err != nil {
		return err
	}
	defer unlock()
	st, a, _, err := e.active()
	if err != nil {
		return err
	}
	if a.Name != name || !a.Started.Equal(started) {
		return nil // reset or restarted meanwhile: the new instance has its own flags and results
	}
	if len(rs) > 0 {
		a.setResults(rs, e.Now())
		e.updateProgress(l, func(p *course.Progress) {
			for _, r := range rs {
				if ck := checkByID(l, r.ID); ck != nil && !r.Errored {
					p.RecordCheck(l, r.ID, r.Pass, course.ByReplayed, e.Now())
				}
			}
		})
	}
	a.Replaying = false
	return e.Store.Save(st)
}

// DemoFix opens the demonstration window of task, reveals all its hints and runs its solution steps. Passes of
// the task's checks count as assisted.
func (e *Engine) DemoFix(ctx context.Context, task string) (string, error) {
	unlock, err := e.lock(ctx)
	if err != nil {
		return "", err
	}
	st, a, l, err := e.active()
	if err == nil && !hasTask(l, task) {
		err = fmt.Errorf("lab %s has no task %q", l.ID, task)
	}
	if err == nil && !l.HasTaskSteps() {
		err = noTaskSteps(l)
	}
	if err != nil {
		unlock()
		return "", err
	}
	e.markAssisted(l, a, task)
	err = e.Store.Save(st)
	name := a.Name
	unlock()
	if err != nil {
		return "", err
	}
	return e.runSteps(ctx, name, l.StepsForTasks([]string{task}))
}

// markAssisted opens the demonstration window of task and counts all its hints as revealed, in the active lab
// state a and in the course record. The caller holds the engine lock and saves state.
func (e *Engine) markAssisted(l *labspec.Lab, a *Active, task string) {
	if a.Demo == nil {
		a.Demo = map[string]bool{}
	}
	a.Demo[task] = true
	if a.Hints == nil {
		a.Hints = map[string]int{}
	}
	var checks []labspec.Check
	for _, c := range l.Checks {
		if c.Task == task {
			checks = append(checks, c)
			a.Hints[c.ID] = len(c.Hints)
		}
	}
	e.updateProgress(l, func(p *course.Progress) {
		p.OpenDemo(l, task) // kept until redo_task: survives reset, stop and resume
		for _, c := range checks {
			if len(c.Hints) > 0 {
				p.RecordHint(l, c.ID, len(c.Hints), e.Now())
			}
		}
	})
}

// Apply runs cmd on node of the active lab and opens the demonstration window of the named task and of the current
// task (when they differ), counting their hints as revealed. It returns the tasks it marked, comma separated ("" when
// none is left).
func (e *Engine) Apply(ctx context.Context, node, cmd, task string) (string, int, string, error) {
	unlock, err := e.lock(ctx)
	if err != nil {
		return "", -1, "", err
	}
	st, a, l, err := e.active()
	if err != nil {
		unlock()
		return "", -1, "", err
	}
	nodes, err := l.TopologyNodes()
	if err != nil {
		unlock()
		return "", -1, "", err
	}
	if !nodes[node] {
		unlock()
		return "", -1, "", fmt.Errorf("unknown node %q in lab %s", node, l.ID)
	}
	if task != "" && !hasTask(l, task) {
		unlock()
		return "", -1, "", fmt.Errorf("lab %s has no task %q; tasks: %s", l.ID, task, taskIDs(l))
	}
	// The server cannot tell which checks a command affects, so it marks the named task and the current one:
	// over-marking is the honest direction.
	var marked []string
	for _, t := range []string{task, e.currentTask(l, a)} {
		if t != "" && !slices.Contains(marked, t) {
			marked = append(marked, t)
		}
	}
	task = strings.Join(marked, ", ")
	for _, t := range marked {
		e.markAssisted(l, a, t)
	}
	if len(marked) > 0 {
		if err := e.Store.Save(st); err != nil {
			unlock()
			return "", -1, "", err
		}
	}
	name := a.Name
	unlock()
	out, exit, err := e.Exec.Run(ctx, runner.ContainerName(name, node), cmd, defaultStepLimit)
	return out, exit, task, err
}

func taskIDs(l *labspec.Lab) string {
	ids := make([]string, len(l.Tasks))
	for i, t := range l.Tasks {
		ids[i] = t.ID
	}
	return strings.Join(ids, ", ")
}

// currentTask is the first task with an unpassed check (by progress when enabled, else by the last results).
func (e *Engine) currentTask(l *labspec.Lab, a *Active) string {
	if e.Progress != nil {
		if p, err := e.Progress.Load(); err == nil {
			p.Refresh(l)
			if lp := p.Labs[l.ID]; lp != nil {
				return lp.CurrentTask
			}
		}
	}
	for _, t := range l.Tasks {
		for _, c := range l.Checks {
			if c.Task == t.ID && !a.Results[c.ID].Pass {
				return t.ID
			}
		}
	}
	return ""
}

// ForgetProgress deletes the recorded progress of one lab, or of every lab when labID is empty, under the engine
// lock. It never touches the running lab or state.json.
func (e *Engine) ForgetProgress(ctx context.Context, labID string) error {
	if e.Progress == nil {
		return errors.New("course progress is disabled; nothing to forget")
	}
	if labID != "" {
		if _, err := labspec.Find(e.Labs, labID); err != nil {
			return err
		}
	}
	unlock, err := e.lock(ctx)
	if err != nil {
		return err
	}
	defer unlock()
	p, err := e.Progress.Load()
	if err != nil {
		return err
	}
	if labID == "" {
		p.Labs = map[string]*course.LabProgress{}
	} else {
		delete(p.Labs, labID)
	}
	return e.Progress.Save(p)
}
