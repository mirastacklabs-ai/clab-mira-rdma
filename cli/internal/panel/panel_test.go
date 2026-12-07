// SPDX-License-Identifier: Apache-2.0

package panel

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"net"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/lab"
)

type fake struct {
	checkTasks []string
	hints      []string
	block      chan struct{} // when set, Check waits on it
	entered    chan struct{}
	noLab      bool
}

func (f *fake) StatusDoc() (*lab.StatusDoc, error) {
	if f.noLab {
		return nil, errors.New("no active lab")
	}
	return &lab.StatusDoc{Lab: "m9", Title: "Nine", Name: "mira-m9", Telemetry: true, GrafanaURL: "http://127.0.0.1:13000",
		CurrentTask: "t1", Tasks: []lab.TaskDoc{{ID: "t1", Title: "One", Checks: []lab.CheckDoc{{ID: "t1-a", Desc: "a", Result: "fail", HintsTotal: 2}}},
			{ID: "t2", Title: "Two", Checks: []lab.CheckDoc{{ID: "t2-b", Desc: "b", Result: "unknown"}}}}}, nil
}

func (f *fake) Check(ctx context.Context, task string) ([]lab.Result, error) {
	f.checkTasks = append(f.checkTasks, task)
	if f.block != nil {
		f.entered <- struct{}{}
		<-f.block
	}
	return []lab.Result{{ID: task + "-x", Task: task, Pass: true}}, nil
}

func (f *fake) HintText(_ context.Context, id string) (string, error) {
	f.hints = append(f.hints, id)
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
	if code, _, _ := do(t, "GET", ts.URL+"/solution.md", nil); code != 404 {
		t.Errorf("unknown path %d", code)
	}
	if strings.Contains(strings.ToLower(page+body), "solution") {
		t.Error("solutions must not appear")
	}
}

func TestNoActiveLab(t *testing.T) {
	ts, addr := start(t, &fake{noLab: true})
	if code, _, _ := do(t, "GET", ts.URL+"/api/status", nil); code != 409 {
		t.Errorf("status: %d", code)
	}
	if code, _, _ := do(t, "POST", ts.URL+"/api/check?task=t1", postHdr(addr)); code != 409 {
		t.Errorf("check: %d", code)
	}
}
