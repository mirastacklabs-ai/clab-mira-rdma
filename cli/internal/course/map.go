// SPDX-License-Identifier: Apache-2.0

package course

import (
	"sort"
	"strconv"
	"strings"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/labspec"
)

// MapLab is one lab on the curriculum map.
type MapLab struct {
	ID               string   `json:"id"`
	Module           string   `json:"module"`
	Title            string   `json:"title"`
	Summary          string   `json:"summary"`
	Status           string   `json:"status"`
	CurrentTask      string   `json:"current_task,omitempty"`
	TasksDone        int      `json:"tasks_done"`
	Tasks            int      `json:"tasks"`
	Hints            int      `json:"hints"`
	Assisted         int      `json:"assisted"`
	Replayed         int      `json:"replayed"`
	Requires         []string `json:"requires,omitempty"`
	RecommendedFirst []string `json:"recommended_first,omitempty"`
	// Updated is true when the lab changed since the learner worked on it. Nothing is reset.
	Updated bool `json:"updated,omitempty"`
	// TaskList is the per-task status (Tasks is only the count).
	TaskList []MapTask `json:"task_list"`
}

// MapTask is one task of a lab with the learner's status on it.
type MapTask struct {
	ID       string `json:"id"`
	Title    string `json:"title"`
	Done     bool   `json:"done"`
	Checks   int    `json:"checks"`
	Passed   int    `json:"passed"`
	Hints    int    `json:"hints"`
	Assisted int    `json:"assisted"`
	Replayed int    `json:"replayed"`
}

// Map is the whole curriculum with the learner's status.
type Map struct {
	Labs     []MapLab `json:"labs"`
	Done     int      `json:"done"`
	Total    int      `json:"total"`
	Hints    int      `json:"hints"`
	Assisted int      `json:"assisted"`
}

func moduleNum(m string) int {
	n, err := strconv.Atoi(strings.TrimLeft(strings.ToUpper(m), "M"))
	if err != nil {
		return 1 << 30
	}
	return n
}

// BuildMap lists the labs in module order (M0..M10) with their progress. p may be nil.
func BuildMap(labs []*labspec.Lab, p *Progress) Map {
	sorted := append([]*labspec.Lab(nil), labs...)
	sort.SliceStable(sorted, func(i, j int) bool {
		a, b := moduleNum(sorted[i].Module), moduleNum(sorted[j].Module)
		if a != b {
			return a < b
		}
		return sorted[i].ID < sorted[j].ID
	})
	done := map[string]bool{}
	if p != nil {
		for _, l := range sorted {
			if lp := p.Labs[l.ID]; lp != nil {
				if st, _ := lp.live(l); st == Done {
					done[l.ID] = true
				}
			}
		}
	}
	known := map[string]bool{}
	for _, l := range sorted {
		known[l.ID] = true
	}
	m := Map{Labs: []MapLab{}, Total: len(sorted)}
	for _, l := range sorted {
		ml := MapLab{ID: l.ID, Module: l.Module, Title: l.Title, Summary: l.Summary, Status: NotStarted,
			Tasks: len(l.Tasks), Requires: l.Requires, TaskList: []MapTask{}}
		for _, t := range l.Tasks {
			ml.TaskList = append(ml.TaskList, MapTask{ID: t.ID, Title: t.Title})
		}
		var lp *LabProgress
		if p != nil {
			lp = p.Labs[l.ID]
		}
		if lp != nil {
			ml.Status, ml.CurrentTask = lp.live(l) // from the current checks: a done lab that gained one is not done
			ml.Updated = lp.LabDigest != "" && lp.LabDigest != LabDigest(l)
			for _, ck := range l.Checks { // unknown ids in lp.Checks are ignored
				c := lp.Checks[ck.ID]
				if c == nil {
					continue
				}
				ml.Hints += c.Hints
				if c.Passed != nil {
					switch c.By {
					case ByAssisted:
						ml.Assisted++
					case ByReplayed:
						ml.Replayed++
					}
				}
			}
		}
		for i, t := range l.Tasks {
			mt := &ml.TaskList[i]
			for _, ck := range l.Checks {
				if ck.Task != t.ID {
					continue
				}
				mt.Checks++
				if lp == nil {
					continue
				}
				c := lp.Checks[ck.ID]
				if c == nil {
					continue
				}
				mt.Hints += c.Hints
				if c.Passed != nil {
					mt.Passed++
					switch c.By {
					case ByAssisted:
						mt.Assisted++
					case ByReplayed:
						mt.Replayed++
					}
				}
			}
			mt.Done = lp != nil && mt.Passed == mt.Checks
			if mt.Done {
				ml.TasksDone++
			}
		}
		if ml.Status == NotStarted {
			ml.TasksDone = 0
		}
		for _, r := range l.Requires {
			if known[r] && !done[r] {
				ml.RecommendedFirst = append(ml.RecommendedFirst, r)
			}
		}
		if ml.Status == Done {
			m.Done++
		}
		m.Hints += ml.Hints
		m.Assisted += ml.Assisted
		m.Labs = append(m.Labs, ml)
	}
	return m
}
