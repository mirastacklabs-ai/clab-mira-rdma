// SPDX-License-Identifier: Apache-2.0

package panel

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"reflect"
	"strings"
	"testing"
	"time"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/course"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/lab"
)

type fake struct {
	grafana    string // overrides the Grafana URL when set
	failErr    error  // returned by Check and HintText when set
	checkTasks []string
	hints      []string
	block      chan struct{} // when set, Check waits on it
	entered    chan struct{}
	noLab      bool
	stateErr   error
	resumed    []string
	resumeErr  error
	courseErr  error
}

func (f *fake) Course() (*course.Map, error) {
	if f.courseErr != nil {
		return nil, f.courseErr
	}
	return &course.Map{Total: 2, Done: 1, Hints: 3, Assisted: 1, Labs: []course.MapLab{
		{ID: "m0", Module: "M0", Title: "Zero", Status: course.Done, Tasks: 2, TasksDone: 2},
		{ID: "m9", Module: "M9", Title: "Nine", Status: course.InProgress, Tasks: 3, TasksDone: 1, Requires: []string{"m0"}},
	}}, nil
}

func (f *fake) Resume(_ context.Context, labID string) (string, error) {
	f.resumed = append(f.resumed, labID)
	return "t2", f.resumeErr
}

func (f *fake) StatusDoc() (*lab.StatusDoc, error) {
	if f.noLab {
		if f.stateErr != nil {
			return nil, f.stateErr
		}
		return nil, fmt.Errorf("%w (/secret/path)", lab.ErrNoActiveLab)
	}
	g := "http://127.0.0.1:13000"
	if f.grafana != "" {
		g = f.grafana
	}
	return &lab.StatusDoc{Lab: "m9", Title: "Nine", Name: "mira-m9", Telemetry: true, GrafanaURL: g,
		CurrentTask: "t1", Tasks: []lab.TaskDoc{{ID: "t1", Title: "One", Checks: []lab.CheckDoc{{ID: "t1-a", Desc: "a", Result: "fail", HintsTotal: 2}}},
			{ID: "t2", Title: "Two", Checks: []lab.CheckDoc{{ID: "t2-b", Desc: "b", Result: "unknown"}}}}}, nil
}

func (f *fake) Check(ctx context.Context, task string) ([]lab.Result, error) {
	f.checkTasks = append(f.checkTasks, task)
	if f.failErr != nil {
		return nil, f.failErr
	}
	if f.block != nil {
		f.entered <- struct{}{}
		<-f.block
	}
	return []lab.Result{{ID: task + "-x", Task: task, Pass: true}}, nil
}

func (f *fake) HintText(_ context.Context, id string) (string, error) {
	f.hints = append(f.hints, id)
	if f.failErr != nil {
		return "", f.failErr
	}
	return "hint 1/2 for " + id, nil
}

func start(t *testing.T, f *fake) (*httptest.Server, string) {
	t.Helper()
	ts := httptest.NewUnstartedServer(nil)
	port := ts.Listener.Addr().(*net.TCPAddr).Port
	ts.Config.Handler = NewHandler(f, port)
	ts.Start()
	t.Cleanup(ts.Close)
	return ts, ts.Listener.Addr().String()
}

func do(t *testing.T, method, url string, hdr map[string]string) (int, string, http.Header) {
	t.Helper()
	req, _ := http.NewRequest(method, url, strings.NewReader("{}"))
	for k, v := range hdr {
		if k == "Host" {
			req.Host = v
		} else {
			req.Header.Set(k, v)
		}
	}
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = resp.Body.Close() }()
	b, _ := io.ReadAll(resp.Body)
	return resp.StatusCode, string(b), resp.Header
}

func postHdr(addr string) map[string]string {
	return map[string]string{"Origin": "http://" + addr, "Content-Type": "application/json"}
}

func TestHostGuard(t *testing.T) {
	ts, addr := start(t, &fake{})
	for _, host := range []string{"evil.example:80", "evil.example", "127.0.0.1:1", "127.0.0.1", "localhost"} {
		if code, _, _ := do(t, "GET", ts.URL+"/api/status", map[string]string{"Host": host}); code != 403 {
			t.Errorf("Host %q: %d", host, code)
		}
	}
	port := addr[strings.LastIndex(addr, ":")+1:]
	if code, _, _ := do(t, "GET", ts.URL+"/api/status", map[string]string{"Host": "localhost:" + port}); code != 200 {
		t.Errorf("localhost: %d", code)
	}
}

func TestOriginAndContentType(t *testing.T) {
	f := &fake{}
	ts, addr := start(t, f)
	u := ts.URL + "/api/check?task=t1"
	cases := []struct {
		name string
		hdr  map[string]string
		want int
	}{
		{"missing origin", map[string]string{"Content-Type": "application/json"}, 403},
		{"foreign origin", map[string]string{"Origin": "http://evil.example", "Content-Type": "application/json"}, 403},
		{"null origin", map[string]string{"Origin": "null", "Content-Type": "application/json"}, 403},
		{"other port", map[string]string{"Origin": "http://127.0.0.1:1", "Content-Type": "application/json"}, 403},
		{"https origin", map[string]string{"Origin": "https://" + addr, "Content-Type": "application/json"}, 403},
		{"form content type", map[string]string{"Origin": "http://" + addr, "Content-Type": "text/plain"}, 415},
		{"no content type", map[string]string{"Origin": "http://" + addr}, 415},
		{"ok", postHdr(addr), 200},
	}
	for _, c := range cases {
		if code, _, _ := do(t, "POST", u, c.hdr); code != c.want {
			t.Errorf("%s: %d want %d", c.name, code, c.want)
		}
	}
	if len(f.checkTasks) != 1 {
		t.Errorf("only the valid request may run checks: %v", f.checkTasks)
	}
}

func TestMethodRules(t *testing.T) {
	f := &fake{}
	ts, addr := start(t, f)
	for _, p := range []string{"/api/check?task=t1", "/api/hint?check=t1-a"} {
		if code, _, h := do(t, "GET", ts.URL+p, nil); code != 405 || h.Get("Allow") != "POST" {
			t.Errorf("GET %s: %d", p, code)
		}
		if code, _, _ := do(t, "PUT", ts.URL+p, postHdr(addr)); code != 405 {
			t.Errorf("PUT %s: %d", p, code)
		}
	}
	if code, _, _ := do(t, "POST", ts.URL+"/api/status", postHdr(addr)); code != 405 {
		t.Errorf("POST status: %d", code)
	}
	if code, _, _ := do(t, "POST", ts.URL+"/", postHdr(addr)); code != 405 {
		t.Errorf("POST /: %d", code)
	}
	if len(f.checkTasks)+len(f.hints) != 0 {
		t.Error("wrong-method requests ran something")
	}
}

func TestUnknownIDs(t *testing.T) {
	f := &fake{}
	ts, addr := start(t, f)
	for _, p := range []string{"/api/check", "/api/check?task=nope", "/api/check?task=t1&task=t2", "/api/check?task=t1-a",
		"/api/check?task=t1;id", "/api/hint", "/api/hint?check=t1", "/api/hint?check=t1-a%00", "/api/hint?check=t1-a&check=t2-b"} {
		if code, _, _ := do(t, "POST", ts.URL+p, postHdr(addr)); code != 400 {
			t.Errorf("%s: %d", p, code)
		}
	}
	if len(f.checkTasks)+len(f.hints) != 0 {
		t.Error("invalid ids reached the backend")
	}
	if code, body, _ := do(t, "POST", ts.URL+"/api/hint?check=t2-b", postHdr(addr)); code != 200 || !strings.Contains(body, "t2-b") {
		t.Errorf("hint: %d %s", code, body)
	}
}

func TestBusy409(t *testing.T) {
	f := &fake{block: make(chan struct{}), entered: make(chan struct{}, 1)}
	ts, addr := start(t, f)
	done := make(chan int)
	go func() { c, _, _ := do(t, "POST", ts.URL+"/api/check?task=t1", postHdr(addr)); done <- c }()
	<-f.entered
	if code, _, _ := do(t, "POST", ts.URL+"/api/check?task=t2", postHdr(addr)); code != 409 {
		t.Errorf("second check: %d", code)
	}
	if code, _, _ := do(t, "POST", ts.URL+"/api/hint?check=t1-a", postHdr(addr)); code != 409 {
		t.Errorf("hint while busy: %d", code)
	}
	close(f.block)
	if c := <-done; c != 200 {
		t.Errorf("first check: %d", c)
	}
	if code, _, _ := do(t, "POST", ts.URL+"/api/check?task=t2", postHdr(addr)); code != 200 {
		t.Errorf("after release: %d", code)
	}
}

func TestStatusShapeAndHeaders(t *testing.T) {
	ts, _ := start(t, &fake{})
	code, body, h := do(t, "GET", ts.URL+"/api/status", nil)
	if code != 200 || h.Get("Content-Type") != "application/json" {
		t.Fatalf("%d %v", code, h)
	}
	var d map[string]any
	if err := json.Unmarshal([]byte(body), &d); err != nil {
		t.Fatal(err)
	}
	for _, k := range []string{"lab", "title", "name", "context", "started", "telemetry", "current_task", "tasks"} {
		if _, ok := d[k]; !ok {
			t.Errorf("missing %q", k)
		}
	}
	for k := range h {
		if strings.HasPrefix(strings.ToLower(k), "access-control-") {
			t.Errorf("CORS header %s", k)
		}
	}
	code, page, h := do(t, "GET", ts.URL+"/", nil)
	if code != 200 || !strings.Contains(page, "panel.js") || !strings.Contains(h.Get("Content-Security-Policy"), "frame-src http://127.0.0.1:13000;") {
		t.Errorf("index: %d csp=%q", code, h.Get("Content-Security-Policy"))
	}
	if code, _, _ := do(t, "GET", ts.URL+"/panel.js", nil); code != 200 {
		t.Errorf("panel.js %d", code)
	}
	if !strings.Contains(h.Get("Content-Security-Policy"), "font-src 'self';") {
		t.Errorf("csp lacks font-src 'self': %q", h.Get("Content-Security-Policy"))
	}
	for _, p := range []string{"/fonts/fonts.css", "/fonts/oswald-latin-wght-normal.woff2", "/fonts/jetbrains-mono-latin-400-normal.woff2"} {
		if code, _, _ := do(t, "GET", ts.URL+p, nil); code != 200 {
			t.Errorf("%s %d", p, code)
		}
	}
	if code, _, _ := do(t, "GET", ts.URL+"/solution.md", nil); code != 404 {
		t.Errorf("unknown path %d", code)
	}
	if strings.Contains(strings.ToLower(page+body), "solution") {
		t.Error("solutions must not appear")
	}
}

func TestNoActiveLab(t *testing.T) {
	ts, addr := start(t, &fake{noLab: true})
	if code, _, _ := do(t, "POST", ts.URL+"/api/check?task=t1", postHdr(addr)); code != 409 {
		t.Errorf("check: %d", code)
	}
}

func TestCSPFrameSrcOnlyLoopback(t *testing.T) {
	for _, g := range []string{"https://evil.example", "http://evil.example:3000", "http://127.0.0.1:13000/x", "javascript:alert(1)"} {
		ts, _ := start(t, &fake{grafana: g})
		_, _, h := do(t, "GET", ts.URL+"/", nil)
		if csp := h.Get("Content-Security-Policy"); !strings.Contains(csp, "frame-src 'none';") {
			t.Errorf("%s: csp %q", g, csp)
		}
	}
}

func TestErrorsDoNotLeakPaths(t *testing.T) {
	secret := errors.New("open /Users/someone/.mira/state.json: permission denied")
	ts, addr := start(t, &fake{failErr: secret})
	for _, p := range []string{"/api/check?task=t1", "/api/hint?check=t1-a"} {
		code, body, _ := do(t, "POST", ts.URL+p, postHdr(addr))
		if code != 500 || strings.Contains(body, "/Users") || !strings.Contains(body, `"code"`) {
			t.Errorf("%s: %d %s", p, code, body)
		}
	}
	ts, _ = start(t, &fake{noLab: true})
	if _, body, _ := do(t, "GET", ts.URL+"/api/status", nil); strings.Contains(body, "/secret") {
		t.Errorf("status leaks the raw error: %s", body)
	}
}

type blockingBackend struct {
	fake
	started chan struct{}
	ended   chan error
}

func (b *blockingBackend) Check(ctx context.Context, _ string) ([]lab.Result, error) {
	close(b.started)
	<-ctx.Done() // like exec.CommandContext: only returns once the request context is cancelled
	b.ended <- ctx.Err()
	return nil, ctx.Err()
}

func TestServeShutdownCancelsAndWaits(t *testing.T) {
	b := &blockingBackend{started: make(chan struct{}), ended: make(chan error, 1)}
	ctx, cancel := context.WithCancel(context.Background())
	url := make(chan string, 1)
	done := make(chan error, 1)
	go func() { done <- Serve(ctx, b, 0, func(u string) { url <- u }) }()
	u := <-url
	go func() {
		req, _ := http.NewRequest("POST", u+"api/check?task=t1", strings.NewReader("{}"))
		req.Header.Set("Origin", strings.TrimSuffix(u, "/"))
		req.Header.Set("Content-Type", "application/json")
		if resp, err := http.DefaultClient.Do(req); err == nil {
			_ = resp.Body.Close()
		}
	}()
	<-b.started
	cancel()
	select {
	case err := <-done:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(10 * time.Second):
		t.Fatal("Serve did not return")
	}
	select {
	case err := <-b.ended:
		if !errors.Is(err, context.Canceled) {
			t.Errorf("handler ctx err %v", err)
		}
	default:
		t.Error("Serve returned before the in-flight handler finished")
	}
}

func TestCourseAPI(t *testing.T) {
	f := &fake{}
	ts, _ := start(t, f)
	code, body, _ := do(t, "GET", ts.URL+"/api/course", nil)
	if code != 200 {
		t.Fatalf("course: %d %s", code, body)
	}
	want, _ := f.Course()
	wantJSON, _ := json.Marshal(want)
	var got, exp any
	if err := json.Unmarshal([]byte(body), &got); err != nil {
		t.Fatal(err)
	}
	_ = json.Unmarshal(wantJSON, &exp)
	if !reflect.DeepEqual(got, exp) {
		t.Errorf("course JSON %s want %s", body, wantJSON)
	}
	f.courseErr = errors.New("boom /secret")
	code, body, _ = do(t, "GET", ts.URL+"/api/course", nil)
	if code != 500 || strings.Contains(body, "/secret") {
		t.Errorf("course error: %d %s", code, body)
	}
}

func TestResumeRequiresSameOrigin(t *testing.T) {
	f := &fake{}
	ts, addr := start(t, f)
	u := ts.URL + "/api/course/resume"
	post := func(hdr map[string]string, body string) (int, string) {
		req, _ := http.NewRequest("POST", u, strings.NewReader(body))
		for k, v := range hdr {
			req.Header.Set(k, v)
		}
		resp, err := http.DefaultClient.Do(req)
		if err != nil {
			t.Fatal(err)
		}
		defer func() { _ = resp.Body.Close() }()
		b, _ := io.ReadAll(resp.Body)
		return resp.StatusCode, string(b)
	}
	if c, _ := post(map[string]string{"Content-Type": "application/json"}, `{"lab":"m9"}`); c != 403 {
		t.Errorf("missing origin: %d", c)
	}
	if c, _ := post(map[string]string{"Origin": "http://evil.example", "Content-Type": "application/json"}, `{"lab":"m9"}`); c != 403 {
		t.Errorf("foreign origin: %d", c)
	}
	if c, _ := post(postHdr(addr), `{"lab":"nope"}`); c != 400 {
		t.Errorf("unknown lab: %d", c)
	}
	if c, _ := post(postHdr(addr), `not json`); c != 400 {
		t.Errorf("bad json: %d", c)
	}
	if len(f.resumed) != 0 {
		t.Fatalf("rejected requests resumed: %v", f.resumed)
	}
	c, b := post(postHdr(addr), `{"lab":"m9"}`)
	if c != 200 || !strings.Contains(b, `"task":"t2"`) || len(f.resumed) != 1 || f.resumed[0] != "m9" {
		t.Errorf("ok: %d %s %v", c, b, f.resumed)
	}
	f.resumeErr = &lab.LearnerError{Msg: "lab m0 is already active; run `mira lab stop` first"}
	c, b = post(postHdr(addr), `{"lab":"m9"}`)
	if c != 409 || !strings.Contains(b, "already active") {
		t.Errorf("resume error: %d %s", c, b)
	}
	f.resumeErr = errors.New("open /Users/x/.mira/state.json: permission denied")
	c, b = post(postHdr(addr), `{"lab":"m9"}`)
	if c != 500 || strings.Contains(b, "/Users/x") {
		t.Errorf("path-bearing resume error: %d %s", c, b)
	}
	if c, _, _ := do(t, "GET", u, nil); c != 405 {
		t.Errorf("GET resume: %d", c)
	}
}

func TestPanelServesWithoutActiveLab(t *testing.T) {
	ts, _ := start(t, &fake{noLab: true})
	if c, _, h := do(t, "GET", ts.URL+"/", nil); c != 200 || !strings.Contains(h.Get("Content-Security-Policy"), "frame-src 'none'") {
		t.Errorf("/: %d %v", c, h)
	}
	c, body, _ := do(t, "GET", ts.URL+"/api/status", nil)
	if c != 404 || strings.TrimSpace(body) != `{"error":"no active lab"}` {
		t.Errorf("status: %d %s", c, body)
	}
	if c, _, _ := do(t, "GET", ts.URL+"/api/course", nil); c != 200 {
		t.Errorf("course: %d", c)
	}
}

func TestStatusCorruptStateIs500(t *testing.T) {
	ts, _ := start(t, &fake{noLab: true, stateErr: errors.New("state file /Users/x/state.json is damaged")})
	c, body, _ := do(t, "GET", ts.URL+"/api/status", nil)
	if c != 500 || strings.Contains(body, "/Users/x") {
		t.Errorf("corrupt state: %d %s", c, body)
	}
}
