// SPDX-License-Identifier: Apache-2.0

package lab

import (
	"bytes"
	"context"
	"errors"
	"flag"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"
)

var update = flag.Bool("update", false, "rewrite golden files")

func TestStatusJSONGolden(t *testing.T) {
	h := newHarness(t)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0", ""); err != nil {
		t.Fatal(err)
	}
	st, _ := h.e.Store.Load()
	a := st.Active["ctx"]
	a.Telemetry, a.GrafanaURL = true, "http://127.0.0.1:13000"
	_ = h.e.Store.Save(st)
	var b bytes.Buffer
	if err := h.e.WriteStatusJSON(&b); err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(b.String(), `"current_task": "t1"`) || !strings.Contains(b.String(), `"result": "unknown"`) {
		t.Fatalf("before checks: %s", b.String())
	}
	h.now = time.Unix(2000, 0)
	if _, _, err := h.e.Check(ctx, "t1"); err != nil { // t1-ping and t1-addr fail
		t.Fatal(err)
	}
	if err := h.e.Hint(ctx, "t1-ping"); err != nil {
		t.Fatal(err)
	}
	b.Reset()
	if err := h.e.WriteStatusJSON(&b); err != nil {
		t.Fatal(err)
	}
	golden := filepath.Join("testdata", "status.golden.json")
	if *update {
		if err := os.WriteFile(golden, b.Bytes(), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	want, err := os.ReadFile(golden)
	if err != nil {
		t.Fatal(err)
	}
	if b.String() != string(want) {
		t.Fatalf("status JSON differs from golden (run with -update):\n%s", b.String())
	}
}

func TestCurrentTaskAdvancesAndResetClears(t *testing.T) {
	h := newHarness(t)
	ctx := context.Background()
	_ = h.e.Start(ctx, "t0", "")
	_ = h.e.Solution(ctx, true, true)
	_, _, _ = h.e.Check(ctx, "t1")
	d, err := h.e.StatusDoc()
	if err != nil || d.CurrentTask != "t2" { // t1 passes, t2 never ran
		t.Fatalf("%+v %v", d, err)
	}
	_ = h.e.Reset(ctx)
	if d, _ = h.e.StatusDoc(); d.CurrentTask != "t1" || d.Tasks[0].Checks[0].Result != ResultUnknown {
		t.Fatalf("reset keeps results: %+v", d)
	}
}

func TestOldStateLoads(t *testing.T) {
	dir := t.TempDir()
	p := filepath.Join(dir, "state.json")
	old := `{"active":{"c":{"lab":"m1","name":"mira-m1","context":"c","started":"2026-01-01T00:00:00Z","hints":{"x":1}}}}`
	if err := os.WriteFile(p, []byte(old), 0o644); err != nil {
		t.Fatal(err)
	}
	st, err := Store{Path: p}.Load()
	if err != nil || st.Active["c"].Results != nil || st.Active["c"].Hints["x"] != 1 {
		t.Fatalf("%+v %v", st, err)
	}
	if err := (Store{Path: p}).Save(st); err != nil {
		t.Fatal(err)
	}
	if data, _ := os.ReadFile(p); strings.Contains(string(data), "results") {
		t.Error("empty results must be omitted")
	}
}

func TestConcurrentCheckRecordsKeepEachOther(t *testing.T) {
	h := newHarness(t)
	ctx := context.Background()
	_ = h.e.Start(ctx, "t0", "")
	var wg sync.WaitGroup
	for _, task := range []string{"t1", "t2", "t1", "t2"} {
		wg.Add(1)
		go func() {
			defer wg.Done()
			e := *h.e // separate engine value, same state file, like two processes
			e.Out = &bytes.Buffer{}
			_, _, _ = e.Check(ctx, task)
		}()
	}
	wg.Wait()
	st, _ := h.e.Store.Load()
	if n := len(st.Active["ctx"].Results); n != 3 {
		t.Fatalf("results lost: %d", n)
	}
}

func TestSplitReadme(t *testing.T) {
	good := "# T\nintro\n## Task 1: a\none\n## Task 2 (stretch): b\ntwo\n## What's real\nx\n"
	dir := t.TempDir()
	_ = os.WriteFile(filepath.Join(dir, "README.md"), []byte(good), 0o644)
	got := splitReadme(os.DirFS(dir), 2)
	if len(got) != 2 || strings.Contains(got[0], "two") || !strings.Contains(got[1], "two") || strings.Contains(got[1], "real") {
		t.Fatalf("%q", got)
	}
	if splitReadme(os.DirFS(dir), 3) != nil {
		t.Error("mismatched count must give nil")
	}
}

func TestCancelledOrErroredChecksAreNotRecorded(t *testing.T) {
	h := newHarness(t)
	ctx := context.Background()
	_ = h.e.Start(ctx, "t0", "")
	_ = h.e.Solution(ctx, true, true)
	_, _, _ = h.e.Check(ctx, "t1") // t1 passes and is recorded
	cctx, cancel := context.WithCancel(ctx)
	cancel()
	_, _, _ = h.e.Check(cctx, "t1")
	h.ex.handler = func(string, string) (string, int, error) { return "", 0, errors.New("docker exec failed") }
	_, _, _ = h.e.Check(ctx, "t1")
	d, _ := h.e.StatusDoc()
	if r := d.Tasks[0].Checks[0]; r.Result != ResultPass {
		t.Fatalf("earlier pass overwritten: %+v", r)
	}
}

func TestCheckRacingResetIsNotRecorded(t *testing.T) {
	h := newHarness(t)
	ctx := context.Background()
	_ = h.e.Start(ctx, "t0", "")
	inner := h.ex.handler
	h.ex.handler = func(c, cmd string) (string, int, error) {
		if st, err := h.e.Store.Load(); err == nil && st.Active["ctx"].Started.Equal(time.Unix(1000, 0)) {
			st.Active["ctx"].Started = time.Unix(2000, 0) // a reset happens while the check runs
			_ = h.e.Store.Save(st)
		}
		return inner(c, cmd)
	}
	_, _, _ = h.e.Check(ctx, "t1")
	if st, _ := h.e.Store.Load(); len(st.Active["ctx"].Results) != 0 {
		t.Fatalf("results leaked into the new instance: %+v", st.Active["ctx"].Results)
	}
}

func TestNegativeHintCountsClamped(t *testing.T) {
	dir := t.TempDir()
	p := filepath.Join(dir, "state.json")
	old := `{"active":{"c":{"lab":"m1","name":"mira-m1","context":"c","started":"2026-01-01T00:00:00Z","hints":{"x":-5,"y":2}}}}`
	if err := os.WriteFile(p, []byte(old), 0o644); err != nil {
		t.Fatal(err)
	}
	st, err := Store{Path: p}.Load()
	if err != nil || st.Active["c"].Hints["x"] != 0 || st.Active["c"].Hints["y"] != 2 {
		t.Fatalf("%+v %v", st.Active["c"].Hints, err)
	}
}

func TestInvalidGrafanaURLDropped(t *testing.T) {
	for u, ok := range map[string]bool{"http://127.0.0.1:13000": true, "http://localhost:1": true,
		"https://127.0.0.1:13000": false, "http://evil.example:3000": false, "http://127.0.0.1:13000/x": false,
		"http://127.0.0.1.evil.com:80": false, "": false} {
		if ValidGrafanaURL(u) != ok {
			t.Errorf("%q: want %v", u, ok)
		}
	}
	var b cappedBuf
	_, _ = b.Write(make([]byte, maxHintBytes+10))
	if len(b.String()) != maxHintBytes {
		t.Errorf("cap: %d", len(b.String()))
	}
}
