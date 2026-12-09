// SPDX-License-Identifier: Apache-2.0

package mcp

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strings"

	"github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/lab"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/runner"
)

// ErrDemoNotAsked is the tool error of demo_fix without learner_asked.
const errDemoNotAsked = "demonstrations run only when the learner asks; ask them first"

type noInput struct{}

type labInfoInput struct {
	Lab  string `json:"lab" jsonschema:"lab id or module alias, for example m3-pfc-lossless or m3"`
	Part string `json:"part" jsonschema:"readme, tasks, teacher or real-vs-modelled"`
}

type taskInput struct {
	Task string `json:"task,omitempty" jsonschema:"task id; empty means all tasks"`
}

type hintInput struct {
	Check string `json:"check,omitempty" jsonschema:"check id; empty means the first failing check"`
	All   bool   `json:"all,omitempty" jsonschema:"reveal every hint of the check at once; use it before giving the learner the whole answer, so the course record shows the help"`
}

type showInput struct {
	Node string `json:"node" jsonschema:"lab node name, for example h1 or r1"`
	Cmd  string `json:"cmd" jsonschema:"one read-only command, for example: rdma statistic show"`
}

type metricsInput struct {
	Query string `json:"query" jsonschema:"PromQL expression"`
	Range string `json:"range,omitempty" jsonschema:"look-back window such as 5m for a range query; empty means an instant query"`
}

type applyInput struct {
	Node string `json:"node" jsonschema:"lab node name"`
	Cmd  string `json:"cmd" jsonschema:"shell command to run on the node (a demonstration; marks the task assisted)"`
	Task string `json:"task,omitempty" jsonschema:"task being demonstrated; default: the course's current task"`
}

type demoInput struct {
	Task         string `json:"task" jsonschema:"task id whose solution steps to run"`
	LearnerAsked bool   `json:"learner_asked,omitempty" jsonschema:"true only if the learner explicitly asked for a demonstration"`
}

type startInput struct {
	Lab  string `json:"lab" jsonschema:"lab id or module alias"`
	Name string `json:"name,omitempty" jsonschema:"optional lab instance name"`
}

type resumeInput struct {
	Lab string `json:"lab,omitempty" jsonschema:"lab id; empty means the most recent lab in progress"`
}

type redoInput struct {
	Task string `json:"task" jsonschema:"task id to redo"`
}

func boolp(b bool) *bool { return &b }

func ann(readOnly, destructive, idempotent bool) *mcp.ToolAnnotations {
	return &mcp.ToolAnnotations{ReadOnlyHint: readOnly, DestructiveHint: boolp(destructive),
		IdempotentHint: idempotent, OpenWorldHint: boolp(false)}
}

func text(s string) *mcp.CallToolResult {
	return &mcp.CallToolResult{Content: []mcp.Content{&mcp.TextContent{Text: s}}}
}

func jsonText(v any) (*mcp.CallToolResult, any, error) {
	b, err := json.MarshalIndent(v, "", "  ")
	if err != nil {
		return nil, nil, err
	}
	return text(string(b)), nil, nil
}

// fail maps backend errors to tool errors; a lock timeout becomes the "busy" error.
func fail(err error) error {
	if errors.Is(err, lab.ErrBusy) {
		return errors.New("busy: lab operation in progress")
	}
	return err
}

// withProgress puts a progress reporter for req into ctx (when the client sent a progress token).
func withProgress(ctx context.Context, req *mcp.CallToolRequest) context.Context {
	if req == nil || req.Params == nil || req.Session == nil {
		return ctx
	}
	token := req.Params.GetProgressToken()
	if token == nil {
		return ctx
	}
	n := 0.0
	return WithProgress(ctx, func(line string) {
		n++
		_ = req.Session.NotifyProgress(ctx, &mcp.ProgressNotificationParams{ProgressToken: token, Progress: n, Message: line})
	})
}

func opResult(out string, err error) (*mcp.CallToolResult, any, error) {
	if err != nil {
		return nil, nil, fail(err)
	}
	if strings.TrimSpace(out) == "" {
		out = "done"
	}
	return text(out), nil, nil
}

// shellCommands returns one ready `docker exec` line per node, with the lab's
// docker context when it has one.
func shellCommands(d *lab.StatusDoc, nodes []string) []string {
	ctx := ""
	if d.Context != "" {
		ctx = " --context " + d.Context
	}
	out := make([]string, 0, len(nodes))
	for _, n := range nodes {
		out = append(out, fmt.Sprintf("docker%s exec -it %s bash", ctx, runner.ContainerName(d.Name, n)))
	}
	return out
}

// withShell appends the per-node shell commands to a start/resume result.
func (t *tutor) withShell(out string, err error) (*mcp.CallToolResult, any, error) {
	if err == nil {
		d, derr := t.b.StatusDoc()
		nodes, nerr := t.b.Nodes()
		if derr == nil && nerr == nil && len(nodes) > 0 {
			out = strings.TrimRight(out, "\n") + "\n\nShell:\n" + strings.Join(shellCommands(d, nodes), "\n")
		}
	}
	return opResult(out, err)
}

func (t *tutor) addTools(s *mcp.Server) {
	b := t.b
	mcp.AddTool(s, &mcp.Tool{Name: "course_status", Annotations: ann(true, false, false),
		Description: "Course progress: every lab with its status, hints used and assisted checks, plus the active lab and " +
			"current task. Call this first in a session to orient the learner."},
		func(_ context.Context, _ *mcp.CallToolRequest, _ noInput) (*mcp.CallToolResult, any, error) {
			m, err := b.Course()
			if err != nil {
				return nil, nil, fail(err)
			}
			out := map[string]any{"course": m}
			if d, err := b.StatusDoc(); err == nil {
				out["active_lab"] = d
			}
			return jsonText(out)
		})

	mcp.AddTool(s, &mcp.Tool{Name: "lab_status", Annotations: ann(true, false, false),
		Description: "The running lab: nodes, telemetry (Grafana) URL, tasks and the last check results. Does not run checks."},
		func(_ context.Context, _ *mcp.CallToolRequest, _ noInput) (*mcp.CallToolResult, any, error) {
			d, err := b.StatusDoc()
			if err != nil {
				return nil, nil, fail(err)
			}
			nodes, err := b.Nodes()
			if err != nil {
				return nil, nil, fail(err)
			}
			return jsonText(map[string]any{"status": d, "nodes": nodes, "shell": shellCommands(d, nodes)})
		})

	mcp.AddTool(s, &mcp.Tool{Name: "lab_info", Annotations: ann(true, false, false),
		Description: "A lab's README, its tasks and checks, the teacher notes, or its real-vs-modelled section. " +
			"Works for any lab, running or not."},
		func(_ context.Context, _ *mcp.CallToolRequest, in labInfoInput) (*mcp.CallToolResult, any, error) {
			out, err := b.LabInfo(in.Lab, in.Part)
			return opResult(out, err)
		})

	mcp.AddTool(s, &mcp.Tool{Name: "run_checks", Annotations: ann(false, false, true),
		Description: "Run the checks of one task (or all) in the running lab and record the results as progress, exactly " +
			"like `mira lab check`. The learner should pass checks by their own work."},
		func(ctx context.Context, req *mcp.CallToolRequest, in taskInput) (*mcp.CallToolResult, any, error) {
			out, err := b.Check(withProgress(ctx, req), in.Task)
			return opResult(out, err)
		})

	mcp.AddTool(s, &mcp.Tool{Name: "next_hint", Annotations: ann(false, false, false),
		Description: "Reveal the next hint of a check (the first failing one by default). Same hint counter as the CLI and " +
			"the panel. Share it in your own words. With all=true it reveals and records every hint of the check, for when you are about to give the whole answer."},
		func(ctx context.Context, req *mcp.CallToolRequest, in hintInput) (*mcp.CallToolResult, any, error) {
			out, err := b.HintText(withProgress(ctx, req), in.Check, in.All)
			return opResult(out, err)
		})

	mcp.AddTool(s, &mcp.Tool{Name: "show", Annotations: ann(true, false, false),
		Description: "Run one read-only command on a lab node: `mira-cli show ...`, `rdma statistic|link|dev|res show`, " +
			"`mira-dcb ... show`, `ip [-s -d -j] link|addr|route|neigh show`, `ethtool -S <if>`, `tc -s qdisc|class|filter show`, " +
			"`mira-cli ... --help`, `cat` of one or more files in /root/results, and the bare ib tools (ibstat, ibnetdiscover, sminfo, iblinkinfo, ibroute, ibv_devinfo). " +
			"No pipes, redirects or shell syntax. Nothing here changes the lab."},
		func(ctx context.Context, req *mcp.CallToolRequest, in showInput) (*mcp.CallToolResult, any, error) {
			argv, err := ParseReadOnly(in.Cmd)
			if err != nil {
				return nil, nil, err
			}
			if err := t.checkNode(in.Node); err != nil {
				return nil, nil, err
			}
			out, exit, err := b.Exec(withProgress(ctx, req), in.Node, argv)
			if err != nil {
				return nil, nil, fail(err)
			}
			if exit != 0 {
				out += fmt.Sprintf("\n[exit %d]", exit)
			}
			return opResult(out, nil)
		})

	mcp.AddTool(s, &mcp.Tool{Name: "query_metrics", Annotations: ann(true, false, false),
		Description: "PromQL query against the lab's VictoriaMetrics (through its Grafana). Instant by default; set range " +
			"(for example 5m) for a range query over that look-back window. Only when telemetry is on."},
		func(ctx context.Context, _ *mcp.CallToolRequest, in metricsInput) (*mcp.CallToolResult, any, error) {
			out, err := t.queryMetrics(ctx, in)
			return opResult(out, err)
		})

	mcp.AddTool(s, &mcp.Tool{Name: "apply", Annotations: ann(false, true, false),
		Description: "DEMONSTRATION. Run one command on a lab node. It changes the lab and marks the task you name in " +
			"task and the course's current task as assisted: their checks stop counting as learner passes and all their " +
			"hints count as revealed. The result names every marked task (assisted: t1, t2). Use only when the learner asks you to do it; say what " +
			"will change first."},
		func(ctx context.Context, req *mcp.CallToolRequest, in applyInput) (*mcp.CallToolResult, any, error) {
			out, exit, err := b.Apply(withProgress(ctx, req), in.Node, in.Cmd, in.Task)
			if err != nil {
				return nil, nil, fail(err)
			}
			if exit != 0 {
				out += fmt.Sprintf("\n[exit %d]", exit)
			}
			return opResult(out, nil)
		})

	mcp.AddTool(s, &mcp.Tool{Name: "demo_fix", Annotations: ann(false, true, false),
		Description: "DEMONSTRATION. Run the solution steps of one task. Marks the task assisted and reveals all its hints. " +
			"Requires learner_asked=true, which you may set only if the learner explicitly asked for it."},
		func(ctx context.Context, req *mcp.CallToolRequest, in demoInput) (*mcp.CallToolResult, any, error) {
			if !in.LearnerAsked {
				return nil, nil, errors.New(errDemoNotAsked)
			}
			out, err := b.DemoFix(withProgress(ctx, req), in.Task)
			return opResult(out, err)
		})

	mcp.AddTool(s, &mcp.Tool{Name: "start_lab", Annotations: ann(false, false, false),
		Description: "Start a lab (deploys containers; takes a minute or more). Fails if a lab is already running in this context."},
		func(ctx context.Context, req *mcp.CallToolRequest, in startInput) (*mcp.CallToolResult, any, error) {
			out, err := b.Start(withProgress(ctx, req), in.Lab, in.Name)
			return t.withShell(out, err)
		})

	mcp.AddTool(s, &mcp.Tool{Name: "resume", Annotations: ann(false, true, false),
		Description: "Start a lab and replay the solution steps of the tasks before the current one, so the learner lands on " +
			"their current task. Takes minutes. The replayed tasks are marked replayed, not learner."},
		func(ctx context.Context, req *mcp.CallToolRequest, in resumeInput) (*mcp.CallToolResult, any, error) {
			out, err := b.Resume(withProgress(ctx, req), in.Lab)
			return t.withShell(out, err)
		})

	mcp.AddTool(s, &mcp.Tool{Name: "redo_task", Annotations: ann(false, true, false),
		Description: "Reset the running lab to the start of a task (replaying the earlier tasks) and clear that task's " +
			"assisted and replayed marks so the learner can earn them. Takes minutes."},
		func(ctx context.Context, req *mcp.CallToolRequest, in redoInput) (*mcp.CallToolResult, any, error) {
			out, err := b.RedoTask(withProgress(ctx, req), in.Task)
			return opResult(out, err)
		})

	mcp.AddTool(s, &mcp.Tool{Name: "reset_lab", Annotations: ann(false, true, false),
		Description: "Reset the running lab to its initial configuration, discarding the learner's changes."},
		func(ctx context.Context, req *mcp.CallToolRequest, _ noInput) (*mcp.CallToolResult, any, error) {
			out, err := b.Reset(withProgress(ctx, req))
			return opResult(out, err)
		})

	mcp.AddTool(s, &mcp.Tool{Name: "stop_lab", Annotations: ann(false, true, false),
		Description: "Stop and remove the running lab's containers. Course progress is kept."},
		func(ctx context.Context, req *mcp.CallToolRequest, _ noInput) (*mcp.CallToolResult, any, error) {
			out, err := b.Stop(withProgress(ctx, req))
			return opResult(out, err)
		})
}

// checkNode proves node is part of the active lab's topology.
func (t *tutor) checkNode(node string) error {
	nodes, err := t.b.Nodes()
	if err != nil {
		return fail(err)
	}
	for _, n := range nodes {
		if n == node {
			return nil
		}
	}
	return fmt.Errorf("unknown node %q (nodes: %s)", node, strings.Join(nodes, ", "))
}
