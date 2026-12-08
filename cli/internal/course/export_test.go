// SPDX-License-Identifier: Apache-2.0

package course

import (
	"encoding/json"
	"flag"
	"os"
	"testing"
	"time"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/labspec"
)

var update = flag.Bool("update", false, "rewrite golden files")

func sample() (Map, *Progress) {
	p := NewProgress()
	l0, l3 := m0(), m3()
	p.RecordCheck(l0, "b1", true, ByLearner, t0)
	p.Touch(l0, t0.Add(12*time.Minute))
	p.RecordCheck(l3, "c1", true, ByAssisted, t0)
	p.RecordCheck(l3, "c2", true, ByReplayed, t0)
	p.RecordHint(l3, "c3", 2, t0)
	p.Touch(l3, t0.Add(30*time.Minute))
	return BuildMap([]*labspec.Lab{l3, l0, m5()}, p), p
}

func TestExportMarkdownGolden(t *testing.T) {
	m, p := sample()
	got := ExportMarkdown(m, p)
	if *update {
		_ = os.WriteFile("testdata/export.md", []byte(got), 0o644)
	}
	want, err := os.ReadFile("testdata/export.md")
	if err != nil || string(want) != got {
		t.Fatalf("golden mismatch:\n%s\nwant:\n%s", got, want)
	}
}

func TestExportJSON(t *testing.T) {
	m, p := sample()
	b, err := ExportJSON(m, p)
	if err != nil {
		t.Fatal(err)
	}
	var v struct {
		Done int `json:"done"`
		Labs []struct {
			ID         string   `json:"id"`
			TimeActive int64    `json:"time_active"`
			Assisted   []string `json:"assisted_checks"`
		} `json:"labs"`
	}
	if err := json.Unmarshal(b, &v); err != nil || len(v.Labs) != 3 || v.Labs[1].TimeActive != 900 || v.Labs[1].Assisted[0] != "c1" {
		t.Fatalf("%v: %s", err, b)
	}
}
