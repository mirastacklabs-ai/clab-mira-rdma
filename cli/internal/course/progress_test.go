// SPDX-License-Identifier: Apache-2.0

package course

import (
	"bytes"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/labspec"
)

func TestLoadMissingIsEmpty(t *testing.T) {
	p, err := File{filepath.Join(t.TempDir(), "progress.json")}.Load()
	if err != nil || p.Version != 1 || len(p.Labs) != 0 || p.ReadOnly {
		t.Fatalf("got %+v, %v", p, err)
	}
}

func TestLoadCorrupt(t *testing.T) {
	path := filepath.Join(t.TempDir(), "progress.json")
	_ = os.WriteFile(path, []byte("garbage{"), 0o644)
	_, err := File{path}.Load()
	if err == nil || !strings.Contains(err.Error(), path) || !strings.Contains(err.Error(), "move it aside") {
		t.Fatalf("err = %v", err)
	}
}

func TestLoadNewerVersionReadOnly(t *testing.T) {
	path := filepath.Join(t.TempDir(), "progress.json")
	orig := []byte(`{"version": 2, "labs": {}, "future": true}`)
	_ = os.WriteFile(path, orig, 0o644)
	f := File{path}
	p, err := f.Load()
	if err != nil || !p.ReadOnly {
		t.Fatalf("got %+v, %v", p, err)
	}
	if err := f.Save(p); err == nil {
		t.Fatal("Save must refuse")
	}
	if got, _ := os.ReadFile(path); !bytes.Equal(got, orig) {
		t.Fatalf("file changed: %s", got)
	}
}

func TestSaveLoadRoundTrip(t *testing.T) {
	f := File{filepath.Join(t.TempDir(), "sub", "progress.json")}
	p := NewProgress()
	l := m3()
	p.RecordCheck(l, "c1", true, ByLearner, t0)
	p.Touch(l, t0.Add(5*time.Minute))
	if err := f.Save(p); err != nil {
		t.Fatal(err)
	}
	raw, _ := os.ReadFile(f.Path)
	if !strings.Contains(string(raw), `"time_active": 300`) || !strings.Contains(string(raw), `"version": 1`) {
		t.Fatalf("raw: %s", raw)
	}
	q, err := f.Load()
	if err != nil {
		t.Fatal(err)
	}
	lp := q.Labs[l.ID]
	if lp.TimeActive != 5*time.Minute || lp.Checks["c1"].By != ByLearner || !lp.Checks["c1"].Passed.Equal(t0) {
		t.Fatalf("got %+v", lp)
	}
}

func TestRecordCheckFirstPassWins(t *testing.T) {
	p, l := NewProgress(), m3()
	p.RecordCheck(l, "c1", true, ByLearner, t0)
	p.RecordCheck(l, "c1", true, ByReplayed, t0.Add(time.Minute))
	c := p.Labs[l.ID].Checks["c1"]
	if c.By != ByLearner || !c.Passed.Equal(t0) || c.Attempts != 2 {
		t.Fatalf("got %+v", c)
	}
}

func TestRecordCheckAssistedNotUpgraded(t *testing.T) {
	p, l := NewProgress(), m3()
	p.RecordCheck(l, "c1", true, ByAssisted, t0)
	p.RecordCheck(l, "c1", true, ByLearner, t0.Add(time.Minute))
	if c := p.Labs[l.ID].Checks["c1"]; c.By != ByAssisted {
		t.Fatalf("got %+v", c)
	}
	p.RecordCheck(l, "c3", true, ByLearner, t0) // other task, learner: untouched by ClearTask t1
	p.ClearTask(l, "t1")
	if c := p.Labs[l.ID].Checks["c1"]; c.Passed != nil || c.By != "" {
		t.Fatalf("not cleared: %+v", c)
	}
	if c := p.Labs[l.ID].Checks["c3"]; c.Passed == nil {
		t.Fatal("other task cleared")
	}
	p.RecordCheck(l, "c1", true, ByLearner, t0.Add(time.Hour))
	if c := p.Labs[l.ID].Checks["c1"]; c.By != ByLearner {
		t.Fatalf("got %+v", c)
	}
}

func TestClearTaskKeepsLearnerPasses(t *testing.T) {
	p, l := NewProgress(), m3()
	p.RecordCheck(l, "c1", true, ByLearner, t0)
	p.RecordCheck(l, "c2", true, ByReplayed, t0)
	p.ClearTask(l, "t1")
	if p.Labs[l.ID].Checks["c1"].Passed == nil || p.Labs[l.ID].Checks["c2"].Passed != nil {
		t.Fatalf("got %+v", p.Labs[l.ID].Checks)
	}
}

func TestHintsKeepMax(t *testing.T) {
	p, l := NewProgress(), m3()
	p.RecordHint(l, "c1", 2, t0)
	p.RecordHint(l, "c1", 1, t0)
	if h := p.Labs[l.ID].Checks["c1"].Hints; h != 2 {
		t.Fatalf("hints = %d", h)
	}
}

func TestTouchCapsGap(t *testing.T) {
	p, l := NewProgress(), m3()
	for _, d := range []time.Duration{0, 10 * time.Minute, 50 * time.Minute} {
		p.Touch(l, t0.Add(d))
	}
	if got := p.Labs[l.ID].TimeActive; got != 25*time.Minute {
		t.Fatalf("time active = %v", got)
	}
}

func TestRefreshStatusAndCurrentTask(t *testing.T) {
	p, l := NewProgress(), m3()
	p.Refresh(l)
	if lp := p.Labs[l.ID]; lp.Status != NotStarted || lp.CurrentTask != "" {
		t.Fatalf("got %+v", lp)
	}
	p.RecordCheck(l, "c1", true, ByLearner, t0)
	p.RecordCheck(l, "c2", true, ByLearner, t0)
	if lp := p.Labs[l.ID]; lp.Status != InProgress || lp.CurrentTask != "t2" {
		t.Fatalf("got %+v", lp)
	}
	p.RecordCheck(l, "c3", true, ByLearner, t0)
	if lp := p.Labs[l.ID]; lp.Status != Done || lp.CurrentTask != "" {
		t.Fatalf("got %+v", lp)
	}
}

func TestUnknownIDsKeptIgnored(t *testing.T) {
	f := File{filepath.Join(t.TempDir(), "progress.json")}
	p, l := NewProgress(), m3()
	p.RecordCheck(l, "old-x", true, ByLearner, t0)
	p.RecordHint(l, "old-x", 3, t0)
	p.Labs["gone-lab"] = &LabProgress{Status: Done}
	_ = f.Save(p)
	q, _ := f.Load()
	if q.Labs[l.ID].Checks["old-x"] == nil || q.Labs["gone-lab"] == nil {
		t.Fatal("unknown ids dropped")
	}
	m := BuildMap([]*labspec.Lab{l}, q)
	if m.Hints != 0 || m.Labs[0].Status != InProgress || m.Labs[0].TasksDone != 0 || m.Done != 0 {
		t.Fatalf("counted unknown: %+v", m)
	}
}

func TestDigestChangeMarksUpdated(t *testing.T) {
	p, l := NewProgress(), m3()
	p.RecordCheck(l, "c1", true, ByLearner, t0)
	if BuildMap([]*labspec.Lab{l}, p).Labs[0].Updated {
		t.Fatal("updated without change")
	}
	p.Labs[l.ID].LabDigest = "deadbeef0000"
	m := BuildMap([]*labspec.Lab{l}, p)
	if !m.Labs[0].Updated || p.Labs[l.ID].Checks["c1"].Passed == nil {
		t.Fatalf("got %+v", m.Labs[0])
	}
}

func TestLabDigest(t *testing.T) {
	d := LabDigest(m3())
	if len(d) != 12 || d == LabDigest(m5()) {
		t.Fatalf("digest %q", d)
	}
}

func TestDemoWindowPersistsUntilClearTask(t *testing.T) {
	p, l := NewProgress(), m3()
	p.OpenDemo(l, "t1")
	p.OpenDemo(l, "t1")
	p.OpenDemo(l, "t2")
	data, err := json.Marshal(p)
	if err != nil {
		t.Fatal(err)
	}
	q := NewProgress()
	if err := json.Unmarshal(data, q); err != nil {
		t.Fatal(err)
	}
	if !q.DemoOpen(l, "t1") || !q.DemoOpen(l, "t2") || len(q.Labs[l.ID].Demo) != 2 {
		t.Fatalf("demo %v", q.Labs[l.ID].Demo)
	}
	q.ClearTask(l, "t1")
	if q.DemoOpen(l, "t1") || !q.DemoOpen(l, "t2") {
		t.Fatalf("demo %v", q.Labs[l.ID].Demo)
	}
}

func TestRefreshKeepsStoredDigest(t *testing.T) {
	p, l := NewProgress(), m3()
	p.RecordCheck(l, "c1", true, ByLearner, t0)
	p.Labs[l.ID].LabDigest = "deadbeef0000"
	p.RecordCheck(l, "c2", true, ByLearner, t0)
	if !p.DigestChanged(l) {
		t.Fatal("events must not adopt the new digest")
	}
	p.AdoptDigest(l)
	if p.DigestChanged(l) {
		t.Fatal("AdoptDigest must end the updated note")
	}
}
