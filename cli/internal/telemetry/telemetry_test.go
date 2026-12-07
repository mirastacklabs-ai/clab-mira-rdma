// SPDX-License-Identifier: Apache-2.0

package telemetry

import (
	"flag"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"testing/fstest"
)

var update = flag.Bool("update", false, "rewrite the golden files")

const labsDir = "../../../labs"

func golden(t *testing.T, name string, got []byte) {
	t.Helper()
	p := filepath.Join("testdata", name)
	if *update {
		if err := os.MkdirAll(filepath.Dir(p), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, got, 0o644); err != nil {
			t.Fatal(err)
		}
		return
	}
	want, err := os.ReadFile(p)
	if err != nil {
		t.Fatal(err)
	}
	if string(want) != string(got) {
		t.Errorf("%s differs from golden (run with -update):\n%s", name, got)
	}
}

func TestGolden(t *testing.T) {
	for _, id := range []string{"m3-pfc-lossless", "m5-ecn-dcqcn"} {
		t.Run(id, func(t *testing.T) {
			src, err := os.ReadFile(filepath.Join(labsDir, id, id+".clab.yml"))
			if err != nil {
				t.Fatal(err)
			}
			dir := t.TempDir()
			if err := os.WriteFile(filepath.Join(dir, id+".clab.yml"), src, 0o644); err != nil {
				t.Fatal(err)
			}
			dash := fstest.MapFS{"fabric.json": {Data: []byte(`{"uid":"fabric"}`)}, "notes.txt": {Data: []byte("skip")}}
			res, err := Inject(Options{Dir: dir, Topology: id + ".clab.yml", Lab: "mira-" + id, Context: "colima-mira",
				Dashboards: dash, Generate: func([]byte) (map[string][]byte, error) {
					return map[string][]byte{"topology.json": []byte(`{"uid":"topology"}`)}, nil
				}})
			if err != nil {
				t.Fatal(err)
			}
			if res.URL != "http://127.0.0.1:13000" {
				t.Errorf("url %s", res.URL)
			}
			for rel, g := range map[string]string{
				id + ".clab.yml":       id + "/topology.golden",
				"telemetry/scrape.yml": id + "/scrape.golden",
				"telemetry/grafana/provisioning/datasources/mira-vm.yml": id + "/datasource.golden",
				"telemetry/grafana/provisioning/dashboards/mira.yml":     id + "/provider.golden",
			} {
				b, err := os.ReadFile(filepath.Join(dir, rel))
				if err != nil {
					t.Fatal(err)
				}
				golden(t, g, b)
			}
			for _, rel := range []string{"fabric.json", "topology.json"} {
				fi, err := os.Stat(filepath.Join(dir, "telemetry/grafana/dashboards", rel))
				if err != nil {
					t.Fatal(err)
				}
				if fi.Mode().Perm()&0o044 != 0o044 {
					t.Errorf("%s not world-readable: %v", rel, fi.Mode())
				}
			}
			if _, err := os.Stat(filepath.Join(dir, "telemetry/grafana/dashboards/notes.txt")); err == nil {
				t.Error("non-json file copied")
			}
		})
	}
}

func TestPort(t *testing.T) {
	env := func(m map[string]string) func(string) string { return func(k string) string { return m[k] } }
	for _, c := range []struct {
		ctx  string
		env  map[string]string
		want int
		err  bool
	}{
		{"colima-mira", nil, 13000, false},
		{"colima-mira-amd64", nil, 13001, false},
		{"", nil, 13002, false},
		{"other", nil, 13002, false},
		{"colima-mira", map[string]string{"MIRA_GRAFANA_PORT": "14000"}, 14000, false},
		{"colima-mira", map[string]string{"MIRA_GRAFANA_PORT": "x"}, 0, true},
		{"colima-mira", map[string]string{"MIRA_GRAFANA_PORT": "70000"}, 0, true},
	} {
		got, err := Port(c.ctx, env(c.env))
		if (err != nil) != c.err || got != c.want {
			t.Errorf("Port(%q,%v) = %d, %v", c.ctx, c.env, got, err)
		}
	}
}

func TestAppendNodesRejectsClash(t *testing.T) {
	_, _, err := AppendNodes([]byte("name: x\ntopology:\n  nodes:\n    vm:\n      image: a\n"), 13000)
	if err == nil || !strings.Contains(err.Error(), "already has a node") {
		t.Fatalf("err = %v", err)
	}
}
