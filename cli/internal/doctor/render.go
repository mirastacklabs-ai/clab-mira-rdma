// SPDX-License-Identifier: Apache-2.0

package doctor

import (
	"encoding/json"
	"fmt"
	"io"
	"strings"
)

// WriteJSON writes the report as indented JSON.
func WriteJSON(w io.Writer, rep Report) error {
	enc := json.NewEncoder(w)
	enc.SetIndent("", "  ")
	return enc.Encode(rep)
}

var colors = map[Status]string{Pass: "32", Warn: "33", Fail: "31", Skip: "90"}

// WriteTable writes the human-readable report.
func WriteTable(w io.Writer, rep Report, color bool) error {
	width := 0
	for _, r := range rep.Checks {
		width = max(width, len(r.ID))
	}
	var b strings.Builder
	for _, r := range rep.Checks {
		status := string(r.Status)
		if color {
			status = "\x1b[" + colors[r.Status] + "m" + status + "\x1b[0m"
		}
		fmt.Fprintf(&b, "%s  %-*s  %s\n", status, width, r.ID, r.Detail)
	}
	var fixes []string
	for _, r := range rep.Checks {
		if r.Fix != "" && r.Status != Pass {
			fixes = append(fixes, fmt.Sprintf("  %s: %s\n", r.ID, r.Fix))
		}
	}
	if len(fixes) > 0 {
		b.WriteString("\nFixes:\n" + strings.Join(fixes, ""))
	}
	s := rep.Summary
	fmt.Fprintf(&b, "\n%d passed, %d warnings, %d failed, %d skipped\n", s.Pass, s.Warn, s.Fail, s.Skip)
	_, err := io.WriteString(w, b.String())
	return err
}
