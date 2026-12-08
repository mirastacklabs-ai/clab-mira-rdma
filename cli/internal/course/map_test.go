// SPDX-License-Identifier: Apache-2.0

package course

import (
	"reflect"
	"testing"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/labspec"
)

func TestRecommendedFirst(t *testing.T) {
	p := NewProgress()
	labs := []*labspec.Lab{m5(), m3(), m0()} // unordered on purpose
	m := BuildMap(labs, p)
	var ids []string
	for _, l := range m.Labs {
		ids = append(ids, l.Module)
	}
	if !reflect.DeepEqual(ids, []string{"M0", "M3", "M5"}) {
		t.Fatalf("order %v", ids)
	}
	if got := m.Labs[2].RecommendedFirst; !reflect.DeepEqual(got, []string{"m3-pfc-lossless"}) {
		t.Fatalf("got %v", got)
	}
	for _, id := range []string{"c1", "c2", "c3"} {
		p.RecordCheck(m3(), id, true, ByLearner, t0)
	}
	m = BuildMap(labs, p)
	if len(m.Labs[2].RecommendedFirst) != 0 || m.Done != 1 || m.Total != 3 {
		t.Fatalf("got %+v", m)
	}
}

func TestBuildMapCounts(t *testing.T) {
	p, l := NewProgress(), m3()
	p.RecordCheck(l, "c1", true, ByAssisted, t0)
	p.RecordCheck(l, "c2", true, ByReplayed, t0)
	p.RecordHint(l, "c3", 2, t0)
	ml := BuildMap([]*labspec.Lab{l}, p).Labs[0]
	if ml.TasksDone != 1 || ml.Tasks != 2 || ml.Assisted != 1 || ml.Replayed != 1 || ml.Hints != 2 || ml.CurrentTask != "t2" {
		t.Fatalf("got %+v", ml)
	}
}

func TestBuildMapTaskList(t *testing.T) {
	p, l := NewProgress(), m3()
	p.RecordCheck(l, "c1", true, ByAssisted, t0)
	p.RecordCheck(l, "c2", true, ByReplayed, t0)
	p.RecordHint(l, "c3", 2, t0)
	got := BuildMap([]*labspec.Lab{l}, p).Labs[0].TaskList
	want := []MapTask{
		{ID: "t1", Title: "t1", Done: true, Checks: 2, Passed: 2, Assisted: 1, Replayed: 1},
		{ID: "t2", Title: "t2", Checks: 1, Hints: 2},
	}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("got %+v want %+v", got, want)
	}
	if fresh := BuildMap([]*labspec.Lab{m3()}, nil).Labs[0].TaskList; len(fresh) != 2 || fresh[0].Done {
		t.Fatalf("no progress: %+v", fresh)
	}
}
