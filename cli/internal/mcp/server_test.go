// SPDX-License-Identifier: Apache-2.0

package mcp

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/course"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/lab"
)

type fake struct {
	status  *lab.StatusDoc
	nodes   []string
	grafana string
	execs   [][]string
	applied []string
	busy    bool
	info    map[string]string
	hintAll bool
}

func (f *fake) StatusDoc() (*lab.StatusDoc, error) {
	if f.status == nil {
		return nil, errors.New("no active lab in this docker context; run `mira lab start <lab>`")
	}
	return f.status, nil
}
func (f *fake) Nodes() ([]string, error) {
	if _, err := f.StatusDoc(); err != nil {
		return nil, err
	}
	return f.nodes, nil
}
func (f *fake) Course() (course.Map, error) { return course.Map{Total: 11, Done: 2}, nil }
func (f *fake) Check(context.Context, string) (string, error) {
	return "pass c1", nil
}
func (f *fake) HintText(_ context.Context, _ string, all bool) (string, error) {
	f.hintAll = all
	return "hint 1", nil
}
func (f *fake) LabInfo(id, part string) (string, error) {
	if s, ok := f.info[id+"/"+part]; ok {
		return s, nil
	}
	return "", fmt.Errorf("lab %s has no %s", id, part)
}
func (f *fake) Exec(_ context.Context, _ string, argv []string) (string, int, error) {
	f.execs = append(f.execs, argv)
	return "out of " + strings.Join(argv, " "), 0, nil
}
func (f *fake) Apply(_ context.Context, node, cmd, task string) (string, int, error) {
	f.applied = append(f.applied, node+":"+cmd+":"+task)
	return "applied", 0, nil
}
func (f *fake) DemoFix(context.Context, string) (string, error) { return "demo ran", nil }
func (f *fake) Start(ctx context.Context, id, _ string) (string, error) {
	if f.busy {
		return "", lab.ErrBusy
	}
	ReportProgress(ctx, "deploying "+id)
	return "deploying " + id + "\nlab is up", nil
}
func (f *fake) Resume(context.Context, string) (string, error)   { return "resumed", nil }
func (f *fake) RedoTask(context.Context, string) (string, error) { return "redone", nil }
func (f *fake) Reset(context.Context) (string, error)            { return "reset", nil }
func (f *fake) Stop(context.Context) (string, error)             { return "stopped", nil }
func (f *fake) GrafanaURL() (string, error) {
	if _, err := f.StatusDoc(); err != nil {
		return "", err
	}
	return f.grafana, nil
}

func newFake() *fake {
	return &fake{
		nodes: []string{"h1", "h2", "r1"},
		status: &lab.StatusDoc{Lab: "m3-pfc-lossless", Title: "PFC", CurrentTask: "t2", Telemetry: true,
			Tasks: []lab.TaskDoc{{ID: "t1", Checks: []lab.CheckDoc{{ID: "c0", Result: "pass"}}},
				{ID: "t2", Checks: []lab.CheckDoc{{ID: "c-pause", Desc: "pause frames seen", Result: "fail", Reason: "0 frames", HintsTotal: 3}}}}},
		info: map[string]string{
			"m3-pfc-lossless/readme": "# readme text", "m3-pfc-lossless/tasks": "tasks text",
			"m3-pfc-lossless/teacher": "teacher text", "m3-pfc-lossless/real-vs-modelled": "rvm text",
		},
	}
}

func connect(t *testing.T, b Backend, opts *mcp.ClientOptions) *mcp.ClientSession {
	t.Helper()
	ctx := context.Background()
	st, ct := mcp.NewInMemoryTransports()
	ss, err := NewServer(b, "test").Connect(ctx, st, nil)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = ss.Close() })
	cs, err := mcp.NewClient(&mcp.Implementation{Name: "t", Version: "0"}, opts).Connect(ctx, ct, nil)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = cs.Close() })
	return cs
}

func call(t *testing.T, cs *mcp.ClientSession, name string, args any) (string, bool) {
	t.Helper()
	res, err := cs.CallTool(context.Background(), &mcp.CallToolParams{Name: name, Arguments: args})
	if err != nil {
		t.Fatalf("%s: protocol error %v", name, err)
	}
	var sb strings.Builder
	for _, c := range res.Content {
		if tc, ok := c.(*mcp.TextContent); ok {
			sb.WriteString(tc.Text)
		}
	}
	return sb.String(), res.IsError
}

func TestToolListAndAnnotations(t *testing.T) {
	cs := connect(t, newFake(), nil)
	res, err := cs.ListTools(context.Background(), nil)
	if err != nil {
		t.Fatal(err)
	}
	type flags struct{ ro, destructive, idem bool }
	want := map[string]flags{
		"course_status": {ro: true}, "lab_status": {ro: true}, "lab_info": {ro: true}, "show": {ro: true},
		"query_metrics": {ro: true}, "run_checks": {idem: true}, "next_hint": {}, "start_lab": {},
		"apply": {destructive: true}, "demo_fix": {destructive: true}, "resume": {destructive: true},
		"redo_task": {destructive: true}, "reset_lab": {destructive: true}, "stop_lab": {destructive: true},
	}
	if len(res.Tools) != len(want) {
		t.Fatalf("got %d tools, want %d", len(res.Tools), len(want))
	}
	for _, tl := range res.Tools {
		w, ok := want[tl.Name]
		if !ok {
			t.Errorf("unexpected tool %s", tl.Name)
			continue
		}
		a := tl.Annotations
		if a == nil {
			t.Errorf("%s: no annotations", tl.Name)
			continue
		}
		destructive := !a.ReadOnlyHint && (a.DestructiveHint == nil || *a.DestructiveHint)
		got := flags{a.ReadOnlyHint, destructive, a.IdempotentHint}
		if got != w {
			t.Errorf("%s: flags %+v, want %+v", tl.Name, got, w)
		}
	}
}

func TestInstructionsEmbedded(t *testing.T) {
	cs := connect(t, newFake(), nil)
	ins := cs.InitializeResult().Instructions
	for _, s := range []string{"Socratic", "next_hint", "learner_asked", "real-vs-modelled", "teacher"} {
		if !strings.Contains(ins, s) {
			t.Errorf("instructions lack %q", s)
		}
	}
}

func TestToolsNeverWriteStdout(t *testing.T) {
	r, w, err := os.Pipe()
	if err != nil {
		t.Fatal(err)
	}
	old := os.Stdout
	os.Stdout = w
	cs := connect(t, newFake(), nil)
	out, isErr := call(t, cs, "start_lab", map[string]any{"lab": "m3"})
	os.Stdout = old
	_ = w.Close()
	leaked, _ := io.ReadAll(r)
	if isErr || !strings.Contains(out, "deploying m3") || !strings.Contains(out, "lab is up") {
		t.Fatalf("result %q err=%v", out, isErr)
	}
	if len(leaked) != 0 {
		t.Fatalf("server wrote to stdout: %q", leaked)
	}
}

func TestProgressForwarded(t *testing.T) {
	var mu sync.Mutex
	var lines []string
	got := make(chan struct{}, 8)
	cs := connect(t, newFake(), &mcp.ClientOptions{ProgressNotificationHandler: func(_ context.Context, r *mcp.ProgressNotificationClientRequest) {
		mu.Lock()
		lines = append(lines, r.Params.Message)
		mu.Unlock()
		got <- struct{}{}
	}})
	params := &mcp.CallToolParams{Name: "start_lab", Arguments: map[string]any{"lab": "m3"}}
	params.SetProgressToken("tok")
	if _, err := cs.CallTool(context.Background(), params); err != nil {
		t.Fatal(err)
	}
	select {
	case <-got:
	case <-time.After(5 * time.Second):
		t.Fatal("no progress notification within 5s")
	}
	mu.Lock()
	defer mu.Unlock()
	if len(lines) != 1 || lines[0] != "deploying m3" {
		t.Fatalf("progress lines %v", lines)
	}
}

func TestDemoFixNeedsLearnerAsked(t *testing.T) {
	cs := connect(t, newFake(), nil)
	out, isErr := call(t, cs, "demo_fix", map[string]any{"task": "t2"})
	if !isErr || out != "demonstrations run only when the learner asks; ask them first" {
		t.Fatalf("got %q err=%v", out, isErr)
	}
	out, isErr = call(t, cs, "demo_fix", map[string]any{"task": "t2", "learner_asked": true})
	if isErr || out != "demo ran" {
		t.Fatalf("got %q err=%v", out, isErr)
	}
}

func TestShowRefusesNonReadOnly(t *testing.T) {
	f := newFake()
	cs := connect(t, f, nil)
	for _, cmd := range []string{"ip link set eth1 down", "rdma statistic show; reboot", "cat /etc/shadow", "rm -rf /"} {
		if out, isErr := call(t, cs, "show", map[string]any{"node": "h1", "cmd": cmd}); !isErr {
			t.Errorf("%q was accepted: %q", cmd, out)
		} else if strings.Contains(out, "apply") || strings.Count(out, "read-only") != 1 {
			t.Errorf("%q: refusal %q should state once what show allows and not mention apply", cmd, out)
		}
	}
	if len(f.execs) != 0 {
		t.Fatalf("backend ran %v", f.execs)
	}
	out, isErr := call(t, cs, "show", map[string]any{"node": "h1", "cmd": "rdma statistic show"})
	if isErr || !strings.Contains(out, "rdma statistic show") || len(f.execs) != 1 {
		t.Fatalf("got %q err=%v execs=%v", out, isErr, f.execs)
	}
}

func TestShowRejectsUnknownNode(t *testing.T) {
	f := newFake()
	cs := connect(t, f, nil)
	out, isErr := call(t, cs, "show", map[string]any{"node": "h9; id", "cmd": "rdma statistic show"})
	if !isErr || !strings.Contains(out, "unknown node") || len(f.execs) != 0 {
		t.Fatalf("got %q err=%v execs=%v", out, isErr, f.execs)
	}
}

func TestBusyMapped(t *testing.T) {
	f := newFake()
	f.busy = true
	cs := connect(t, f, nil)
	out, isErr := call(t, cs, "start_lab", map[string]any{"lab": "m3"})
	if !isErr || out != "busy: lab operation in progress" {
		t.Fatalf("got %q err=%v", out, isErr)
	}
	// Read-only tools answer at once while the lock is held.
	if out, isErr := call(t, cs, "course_status", map[string]any{}); isErr || !strings.Contains(out, `"done": 2`) {
		t.Fatalf("course_status %q err=%v", out, isErr)
	}
}

func TestResourcesListed(t *testing.T) {
	cs := connect(t, newFake(), nil)
	ctx := context.Background()
	res, err := cs.ListResources(ctx, nil)
	if err != nil || len(res.Resources) != 1 || res.Resources[0].URI != "mira://course" {
		t.Fatalf("resources %+v err=%v", res, err)
	}
	tpl, err := cs.ListResourceTemplates(ctx, nil)
	if err != nil {
		t.Fatal(err)
	}
	var got []string
	for _, x := range tpl.ResourceTemplates {
		got = append(got, x.URITemplate)
	}
	for _, p := range []string{"readme", "tasks", "teacher", "real-vs-modelled"} {
		if !contains(got, "mira://lab/{id}/"+p) {
			t.Errorf("template for %s missing: %v", p, got)
		}
	}
	if len(got) != 4 {
		t.Errorf("got %d templates", len(got))
	}
}

func TestLabInfoMatchesResource(t *testing.T) {
	cs := connect(t, newFake(), nil)
	for _, p := range []string{"readme", "tasks", "teacher", "real-vs-modelled"} {
		tool, isErr := call(t, cs, "lab_info", map[string]any{"lab": "m3-pfc-lossless", "part": p})
		r, err := cs.ReadResource(context.Background(), &mcp.ReadResourceParams{URI: "mira://lab/m3-pfc-lossless/" + p})
		if err != nil || isErr {
			t.Fatalf("%s: %v %v", p, err, isErr)
		}
		if r.Contents[0].Text != tool {
			t.Errorf("%s: resource %q != tool %q", p, r.Contents[0].Text, tool)
		}
	}
	r, err := cs.ReadResource(context.Background(), &mcp.ReadResourceParams{URI: "mira://course"})
	if err != nil || !strings.Contains(r.Contents[0].Text, `"total": 11`) {
		t.Fatalf("course resource %+v err=%v", r, err)
	}
}

func TestPromptsInjectContext(t *testing.T) {
	cs := connect(t, newFake(), nil)
	for _, name := range []string{"start", "stuck", "explain", "quiz"} {
		r, err := cs.GetPrompt(context.Background(), &mcp.GetPromptParams{Name: name, Arguments: map[string]string{"target": "h1 rx_pause"}})
		if err != nil {
			t.Fatalf("%s: %v", name, err)
		}
		txt := r.Messages[0].Content.(*mcp.TextContent).Text
		if strings.Contains(txt, "{{") {
			t.Errorf("%s: unreplaced placeholder: %s", name, txt)
		}
		if !strings.Contains(txt, "m3-pfc-lossless") {
			t.Errorf("%s: no lab id in %q", name, txt)
		}
		if name == "stuck" && !strings.Contains(txt, "first failing check: c-pause") {
			t.Errorf("stuck lacks the failing check: %s", txt)
		}
		if name == "explain" && !strings.Contains(txt, "h1 rx_pause") {
			t.Errorf("explain lacks its argument: %s", txt)
		}
	}
	f := newFake()
	f.status = nil
	cs2 := connect(t, f, nil)
	r, err := cs2.GetPrompt(context.Background(), &mcp.GetPromptParams{Name: "start"})
	if err != nil || !strings.Contains(r.Messages[0].Content.(*mcp.TextContent).Text, "No lab is running") {
		t.Fatalf("start without lab: %+v %v", r, err)
	}
}

func TestQueryMetricsNoTelemetry(t *testing.T) {
	f := newFake()
	f.grafana = ""
	cs := connect(t, f, nil)
	out, isErr := call(t, cs, "query_metrics", map[string]any{"query": "up"})
	if !isErr || out != "telemetry is off for this lab (started with --no-telemetry)" {
		t.Fatalf("got %q err=%v", out, isErr)
	}
}

func TestQueryMetricsProxyPath(t *testing.T) {
	var gotPath, gotQuery string
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		gotPath, gotQuery = r.URL.Path, r.URL.RawQuery
		_, _ = w.Write([]byte(`{"status":"success"}`))
	}))
	defer srv.Close()
	f := newFake()
	f.grafana = srv.URL
	cs := connect(t, f, nil)
	out, isErr := call(t, cs, "query_metrics", map[string]any{"query": `rate(x[1m])`})
	if isErr || out != `{"status":"success"}` {
		t.Fatalf("got %q err=%v", out, isErr)
	}
	if gotPath != "/api/datasources/proxy/uid/mira-vm/api/v1/query" || gotQuery != "query=rate%28x%5B1m%5D%29" {
		t.Fatalf("path %q query %q", gotPath, gotQuery)
	}
	if _, isErr := call(t, cs, "query_metrics", map[string]any{"query": "up", "range": "5m"}); isErr {
		t.Fatal("range query failed")
	}
	if gotPath != "/api/datasources/proxy/uid/mira-vm/api/v1/query_range" ||
		!strings.Contains(gotQuery, "start=") || !strings.Contains(gotQuery, "step=5s") {
		t.Fatalf("range path %q query %q", gotPath, gotQuery)
	}
}

func TestRealVsModelled(t *testing.T) {
	md := "# T\n\n## Intro\nx\n\n## What's real vs modelled\nreal part\n\n```\n## not a heading\n```\n\n### Sub\nsub text\n\n## Next\nno\n"
	got, ok := RealVsModelled(md)
	if !ok || !strings.Contains(got, "real part") || !strings.Contains(got, "sub text") ||
		!strings.Contains(got, "## not a heading") || strings.Contains(got, "no\n") || strings.Contains(got, "Intro") {
		t.Fatalf("got %q ok=%v", got, ok)
	}
	if _, ok := RealVsModelled("# T\n## Other\n"); ok {
		t.Fatal("found a section that is not there")
	}
}

func TestQueryMetricsDoesNotFollowRedirects(t *testing.T) {
	var hit atomic.Bool
	target := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { hit.Store(true) }))
	defer target.Close()
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Redirect(w, r, target.URL+"/x", http.StatusFound)
	}))
	defer srv.Close()
	f := newFake()
	f.grafana = srv.URL
	cs := connect(t, f, nil)
	out, isErr := call(t, cs, "query_metrics", map[string]any{"query": "up"})
	if !isErr || hit.Load() {
		t.Fatalf("redirect followed or accepted: hit=%v out=%q err=%v", hit.Load(), out, isErr)
	}
}

func TestNextHintAllArgument(t *testing.T) {
	f := newFake()
	cs := connect(t, f, nil)
	if _, isErr := call(t, cs, "next_hint", map[string]any{"check": "c1"}); isErr || f.hintAll {
		t.Fatalf("plain next_hint: all=%v err=%v", f.hintAll, isErr)
	}
	if _, isErr := call(t, cs, "next_hint", map[string]any{"check": "c1", "all": true}); isErr || !f.hintAll {
		t.Fatalf("next_hint all: all=%v err=%v", f.hintAll, isErr)
	}
}

func TestPersonaCallsNextHintAllBeforeTheWholeAnswer(t *testing.T) {
	cs := connect(t, newFake(), nil)
	ins := cs.InitializeResult().Instructions
	if !strings.Contains(ins, "`all: true`") {
		t.Error("persona rule 6 must tell the tutor to call next_hint with all: true")
	}
	for _, bad := range []string{"cannot run anything on your host", "never on their machine"} {
		if strings.Contains(ins, bad) {
			t.Errorf("persona still says %q", bad)
		}
	}
	if !strings.Contains(ins, "privileged") {
		t.Error("persona must state the real apply boundary")
	}
}

func TestShellCommandsCarryContext(t *testing.T) {
	f := newFake()
	f.status.Name, f.status.Context = "run1", "colima-mira"
	cs := connect(t, f, nil)
	for _, tool := range []string{"lab_status", "start_lab", "resume"} {
		args := map[string]any{"lab": "m3"}
		if tool == "lab_status" {
			args = map[string]any{}
		}
		out, isErr := call(t, cs, tool, args)
		if isErr {
			t.Fatalf("%s: %s", tool, out)
		}
		for _, n := range f.nodes {
			want := "docker --context colima-mira exec -it clab-run1-" + n + " bash"
			if !strings.Contains(out, want) {
				t.Errorf("%s: missing %q in %s", tool, want, out)
			}
		}
	}
	f.status.Context = ""
	out, _ := call(t, cs, "lab_status", map[string]any{})
	if !strings.Contains(out, "docker exec -it clab-run1-h1 bash") || strings.Contains(out, "--context") {
		t.Errorf("no-context form wrong: %s", out)
	}
}
