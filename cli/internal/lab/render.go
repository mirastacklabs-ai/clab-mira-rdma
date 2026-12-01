// SPDX-License-Identifier: Apache-2.0

package lab

import (
	"encoding/json"
	"fmt"
	"io"
	"strings"
	"text/tabwriter"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/labspec"
)

// WriteList prints the lab table, or JSON.
func WriteList(w io.Writer, labs []*labspec.Lab, asJSON bool) error {
	if asJSON {
		ms := make([]labspec.Manifest, len(labs))
		for i, l := range labs {
			ms[i] = l.Manifest
		}
		return writeJSON(w, ms)
	}
	tw := tabwriter.NewWriter(w, 0, 0, 2, ' ', 0)
	_, _ = fmt.Fprintln(tw, "ID\tMODULE\tTITLE\tSUMMARY")
	for _, l := range labs {
		_, _ = fmt.Fprintf(tw, "%s\t%s\t%s\t%s\n", l.ID, l.Module, l.Title, l.Summary)
	}
	return tw.Flush()
}

func writeJSON(w io.Writer, v any) error {
	enc := json.NewEncoder(w)
	enc.SetIndent("", "  ")
	return enc.Encode(v)
}

// WriteResultsJSON prints check results as JSON.
func WriteResultsJSON(w io.Writer, l *labspec.Lab, rs []Result) error {
	pass := 0
	for _, r := range rs {
		if r.Pass {
			pass++
		}
	}
	return writeJSON(w, struct {
		Lab     string   `json:"lab"`
		Results []Result `json:"results"`
		Passed  int      `json:"passed"`
		Failed  int      `json:"failed"`
	}{l.ID, rs, pass, len(rs) - pass})
}

// WriteResults prints check results grouped by task.
func WriteResults(w io.Writer, l *labspec.Lab, rs []Result, color bool) error {
	paint := func(s, code string) string {
		if !color {
			return s
		}
		return "\x1b[" + code + "m" + s + "\x1b[0m"
	}
	width := 0
	for _, r := range rs {
		width = max(width, len(r.ID))
	}
	var b strings.Builder
	pass := 0
	for _, t := range l.Tasks {
		first := true
		for _, r := range rs {
			if r.Task != t.ID {
				continue
			}
			if first {
				fmt.Fprintf(&b, "%s: %s\n", t.ID, t.Title)
				first = false
			}
			status := paint("PASS", "32")
			if r.Pass {
				pass++
			} else {
				status = paint("FAIL", "31")
			}
			fmt.Fprintf(&b, "  %s  %-*s  %s", status, width, r.ID, r.Desc)
			if r.Reason != "" {
				fmt.Fprintf(&b, "  (%s)", r.Reason)
			}
			b.WriteByte('\n')
		}
	}
	fmt.Fprintf(&b, "\n%d passed, %d failed\n", pass, len(rs)-pass)
	if pass < len(rs) {
		b.WriteString("Stuck? Run `mira lab hint`.\n")
	}
	_, err := io.WriteString(w, b.String())
	return err
}
