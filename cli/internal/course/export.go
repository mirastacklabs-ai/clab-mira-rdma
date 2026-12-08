// SPDX-License-Identifier: Apache-2.0

package course

import (
	"encoding/json"
	"fmt"
	"sort"
	"strings"
	"time"
)

func (p *Progress) timeActive(id string) time.Duration {
	if p == nil {
		return 0
	}
	if lp := p.Labs[id]; lp != nil {
		return lp.TimeActive
	}
	return 0
}

// ExportMarkdown renders a summary: labs, tasks done, hints, assisted and replayed checks, time active.
func ExportMarkdown(m Map, p *Progress) string {
	var b strings.Builder
	fmt.Fprintf(&b, "# Course progress\n\n%d of %d labs done. Hints used: %d. Assisted checks: %d.\n\n", m.Done, m.Total, m.Hints, m.Assisted)
	b.WriteString("| Lab | Title | Status | Tasks | Hints | Assisted | Replayed | Minutes active |\n")
	b.WriteString("|---|---|---|---|---|---|---|---|\n")
	for _, l := range m.Labs {
		note := ""
		if l.Updated {
			note = " (lab updated since)"
		}
		fmt.Fprintf(&b, "| %s | %s | %s%s | %d/%d | %d | %d | %d | %d |\n", l.Module, l.Title, l.Status, note,
			l.TasksDone, l.Tasks, l.Hints, l.Assisted, l.Replayed, int(p.timeActive(l.ID).Minutes()))
	}
	return b.String()
}

type exportLab struct {
	MapLab
	TimeActive int64    `json:"time_active"` // seconds
	AssistedBy []string `json:"assisted_checks,omitempty"`
	ReplayedBy []string `json:"replayed_checks,omitempty"`
}

// ExportJSON renders the same summary as JSON (time_active in seconds).
func ExportJSON(m Map, p *Progress) ([]byte, error) {
	out := struct {
		Version  int         `json:"version"`
		Done     int         `json:"done"`
		Total    int         `json:"total"`
		Hints    int         `json:"hints"`
		Assisted int         `json:"assisted"`
		Labs     []exportLab `json:"labs"`
	}{Version, m.Done, m.Total, m.Hints, m.Assisted, []exportLab{}}
	for _, l := range m.Labs {
		e := exportLab{MapLab: l, TimeActive: int64(p.timeActive(l.ID) / time.Second)}
		if p != nil && p.Labs[l.ID] != nil {
			for id, c := range p.Labs[l.ID].Checks {
				if c.Passed == nil {
					continue
				}
				switch c.By {
				case ByAssisted:
					e.AssistedBy = append(e.AssistedBy, id)
				case ByReplayed:
					e.ReplayedBy = append(e.ReplayedBy, id)
				}
			}
			sort.Strings(e.AssistedBy)
			sort.Strings(e.ReplayedBy)
		}
		out.Labs = append(out.Labs, e)
	}
	return json.MarshalIndent(out, "", "  ")
}
