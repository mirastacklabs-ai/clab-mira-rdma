// SPDX-License-Identifier: Apache-2.0

package lab

import (
	"context"
	"fmt"
	"regexp"
	"strconv"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/labspec"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/runner"
)

// Result is the outcome of one check.
type Result struct {
	ID     string `json:"id"`
	Task   string `json:"task"`
	Desc   string `json:"desc"`
	Pass   bool   `json:"pass"`
	Reason string `json:"reason,omitempty"`
	// Errored marks a failure to run the command (exec error, timeout) as opposed to an unmet expectation.
	Errored bool `json:"-"`
}

// Evaluate decides whether a check passed, given its command's stdout, exit status and exec error.
func Evaluate(c labspec.Check, stdout string, exit int, err error) Result {
	r := Result{ID: c.ID, Task: c.Task, Desc: c.Desc}
	fail := func(format string, a ...any) Result { r.Reason = fmt.Sprintf(format, a...); return r }
	if err != nil {
		r.Errored = true
		return fail("%v", err)
	}
	e := c.Expect
	switch {
	case e.Exit != nil:
		if exit != *e.Exit {
			return fail("exit %d, want %d", exit, *e.Exit)
		}
	case e.Regex != "":
		if !regexp.MustCompile(e.Regex).MatchString(stdout) {
			return fail("output does not match /%s/", e.Regex)
		}
	case e.Number != nil:
		n := e.Number
		m := regexp.MustCompile(n.Regex).FindStringSubmatch(stdout)
		if m == nil {
			return fail("no match for /%s/", n.Regex)
		}
		v, perr := strconv.ParseFloat(m[1], 64)
		if perr != nil {
			return fail("%q is not a number", m[1])
		}
		r.Reason = fmt.Sprintf("value %g", v)
		if !labspec.Ops[n.Op](v, n.Value) {
			return fail("value %g, want %s %g", v, n.Op, n.Value)
		}
		r.Pass = true
		return r
	}
	r.Pass = true
	return r
}

// runChecks runs the checks of l (in order) for which keep returns true.
func (e *Engine) runChecks(ctx context.Context, l *labspec.Lab, name string, keep func(labspec.Check) bool) []Result {
	var rs []Result
	for _, c := range l.Checks {
		if keep != nil && !keep(c) {
			continue
		}
		done := e.phase("check " + c.ID)
		out, exit, err := e.Exec.Run(ctx, runner.ContainerName(name, c.Node), c.Cmd, c.Timeout.Std())
		done()
		rs = append(rs, Evaluate(c, out, exit, err))
	}
	return rs
}

// AllPass reports whether every result passed.
func AllPass(rs []Result) bool {
	for _, r := range rs {
		if !r.Pass {
			return false
		}
	}
	return true
}
