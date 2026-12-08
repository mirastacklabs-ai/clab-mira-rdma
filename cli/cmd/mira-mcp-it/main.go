// SPDX-License-Identifier: Apache-2.0

// Command mira-mcp-it is the dev-only MCP tutor gate client (never released): it spawns `mira mcp` over stdio and
// walks a throwaway lab through the tutor tools. It prints `mcp-it: PASS` or `mcp-it: FAIL <step>` and exits 0 only
// on PASS. The lab is stopped on every exit path.
package main

import (
	"context"
	"encoding/json"
	"flag"
	"fmt"
	"os"
	"os/exec"
	"strings"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"
)

type runner struct {
	ctx  context.Context
	sess *mcp.ClientSession
	verb bool
}

// call invokes a tool and returns its text; a tool error is an error.
func (r *runner) call(name string, args map[string]any) (string, error) {
	cctx, cancel := context.WithTimeout(r.ctx, 12*time.Minute)
	defer cancel()
	res, err := r.sess.CallTool(cctx, &mcp.CallToolParams{Name: name, Arguments: args})
	if err != nil {
		return "", err
	}
	var sb strings.Builder
	for _, c := range res.Content {
		if t, ok := c.(*mcp.TextContent); ok {
			sb.WriteString(t.Text)
		}
	}
	if r.verb {
		fmt.Fprintf(os.Stderr, "--- %s %v\n%s\n", name, args, sb.String())
	}
	if res.IsError {
		return sb.String(), fmt.Errorf("tool error: %s", sb.String())
	}
	return sb.String(), nil
}

type courseDoc struct {
	Course struct {
		Labs []struct {
			ID       string `json:"id"`
			Assisted int    `json:"assisted"`
			Replayed int    `json:"replayed"`
			Tasks    []struct {
				ID       string `json:"id"`
				Done     bool   `json:"done"`
				Assisted int    `json:"assisted"`
				Replayed int    `json:"replayed"`
			} `json:"task_list"`
		} `json:"labs"`
	} `json:"course"`
	ActiveLab *struct {
		CurrentTask string `json:"current_task"`
	} `json:"active_lab"`
}

func (r *runner) courseStatus() (*courseDoc, error) {
	out, err := r.call("course_status", map[string]any{})
	if err != nil {
		return nil, err
	}
	var d courseDoc
	if err := json.Unmarshal([]byte(out), &d); err != nil {
		return nil, fmt.Errorf("course_status is not JSON: %w", err)
	}
	return &d, nil
}

// taskMarks returns the assisted and replayed counts of one task of a lab.
func (d *courseDoc) taskMarks(lab, task string) (assisted, replayed int, ok bool) {
	for _, l := range d.Course.Labs {
		if l.ID != lab {
			continue
		}
		for _, t := range l.Tasks {
			if t.ID == task {
				return t.Assisted, t.Replayed, true
			}
		}
	}
	return 0, 0, false
}

func main() {
	miraBin := flag.String("mira", "mira", "path to the mira binary")
	dctx := flag.String("context", "", "docker context passed to `mira mcp --context`")
	labID := flag.String("lab", "m0-rdma-basics", "lab to drive")
	name := flag.String("name", "", "containerlab instance name for start_lab")
	verbose := flag.Bool("v", false, "print every tool result to stderr")
	flag.Parse()

	ctx, cancel := context.WithTimeout(context.Background(), 40*time.Minute)
	defer cancel()
	args := []string{"mcp"}
	if *dctx != "" {
		args = append(args, "--context", *dctx)
	}
	cmd := exec.Command(*miraBin, args...)
	cmd.Stderr = os.Stderr
	client := mcp.NewClient(&mcp.Implementation{Name: "mira-mcp-it", Version: "dev"}, nil)
	sess, err := client.Connect(ctx, &mcp.CommandTransport{Command: cmd}, nil)
	if err != nil {
		fmt.Println("mcp-it: FAIL connect:", err)
		os.Exit(1)
	}
	r := &runner{ctx: ctx, sess: sess, verb: *verbose}
	step, ferr := r.run(*labID, *name)
	// Always stop the lab; ignore "no lab" errors.
	if _, err := r.call("stop_lab", map[string]any{}); err != nil && ferr == nil && !strings.Contains(err.Error(), "no active lab") {
		fmt.Fprintln(os.Stderr, "mcp-it: final stop_lab:", err)
	}
	_ = sess.Close()
	if ferr != nil {
		fmt.Printf("mcp-it: FAIL %s: %v\n", step, ferr)
		os.Exit(1)
	}
	fmt.Println("mcp-it: PASS")
}

func (r *runner) run(labID, name string) (step string, err error) {
	fail := func(s string, e error) (string, error) { return s, e }
	step = "initialize"
	if r.sess.InitializeResult() == nil || r.sess.InitializeResult().ServerInfo.Name != "mira" ||
		r.sess.InitializeResult().Instructions == "" {
		return fail(step, fmt.Errorf("bad initialize result"))
	}

	step = "start_lab"
	if _, err := r.call("start_lab", map[string]any{"lab": labID, "name": name}); err != nil {
		return fail(step, err)
	}
	step = "course_status"
	d, err := r.courseStatus()
	if err != nil {
		return fail(step, err)
	}
	if d.ActiveLab == nil || d.ActiveLab.CurrentTask == "" {
		return fail(step, fmt.Errorf("no current task after start"))
	}
	task := d.ActiveLab.CurrentTask // first task with checks (t2 in m0)

	step = "run_checks (some fail)"
	out, err := r.call("run_checks", map[string]any{})
	if err != nil {
		return fail(step, err)
	}
	if !strings.Contains(strings.ToLower(out), "fail") {
		return fail(step, fmt.Errorf("expected failing checks on a fresh lab, got: %s", out))
	}

	step = "next_hint"
	if out, err = r.call("next_hint", map[string]any{}); err != nil || strings.TrimSpace(out) == "" {
		return fail(step, fmt.Errorf("empty hint or error: %v", err))
	}

	step = "show h1 mira-dev"
	if out, err = r.call("show", map[string]any{"node": "h1", "cmd": "mira-dev"}); err != nil || strings.TrimSpace(out) == "" {
		return fail(step, fmt.Errorf("empty output or error: %v", err))
	}

	step = "demo_fix without learner_asked is refused"
	if _, err = r.call("demo_fix", map[string]any{"task": task}); err == nil {
		return fail(step, fmt.Errorf("demo_fix ran without learner_asked"))
	}

	step = "demo_fix " + task
	if _, err = r.call("demo_fix", map[string]any{"task": task, "learner_asked": true}); err != nil {
		return fail(step, err)
	}
	step = "run_checks " + task
	if _, err = r.call("run_checks", map[string]any{"task": task}); err != nil {
		return fail(step, err)
	}
	step = "course_status shows assisted " + task
	if d, err = r.courseStatus(); err != nil {
		return fail(step, err)
	}
	if a, _, ok := d.taskMarks(labID, task); !ok || a == 0 {
		return fail(step, fmt.Errorf("task %s not marked assisted (found=%v assisted=%d)", task, ok, a))
	}

	step = "redo_task " + task
	if _, err = r.call("redo_task", map[string]any{"task": task}); err != nil {
		return fail(step, err)
	}
	step = "course_status shows marks cleared " + task
	if d, err = r.courseStatus(); err != nil {
		return fail(step, err)
	}
	if a, rp, ok := d.taskMarks(labID, task); !ok || a != 0 || rp != 0 {
		return fail(step, fmt.Errorf("task %s marks not cleared (found=%v assisted=%d replayed=%d)", task, ok, a, rp))
	}

	step = "stop_lab"
	if _, err = r.call("stop_lab", map[string]any{}); err != nil {
		return fail(step, err)
	}
	step = "resume"
	if out, err = r.call("resume", map[string]any{"lab": labID}); err != nil {
		return fail(step, err)
	}
	if !strings.Contains(out, "task "+task) {
		return fail(step, fmt.Errorf("resume did not land on %s: %s", task, out))
	}
	step = "stop_lab (after resume)"
	if _, err = r.call("stop_lab", map[string]any{}); err != nil {
		return fail(step, err)
	}
	return "", nil
}
