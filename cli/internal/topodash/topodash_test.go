// SPDX-License-Identifier: Apache-2.0

package topodash

import (
	"encoding/json"
	"flag"
	"os"
	"path/filepath"
	"testing"
)

var update = flag.Bool("update", false, "rewrite golden files")

const labsDir = "../../../labs"

func TestEthernetName(t *testing.T) {
	for in, want := range map[string]string{"eth1": "Ethernet0", "eth2": "Ethernet4", "eth3": "Ethernet8", "eth10": "Ethernet36"} {
		if got, ok := EthernetName(in); !ok || got != want {
			t.Errorf("%s -> %q %v, want %q", in, got, ok, want)
		}
	}
	for _, bad := range []string{"eth0", "eth", "eth01", "ens3", "Ethernet4", "eth-1", "eth4097", ""} {
		if got, ok := EthernetName(bad); ok {
			t.Errorf("%q accepted as %q", bad, got)
		}
	}
}

func TestFallbackLayout(t *testing.T) {
	nodes := []Node{{Name: "h1"}, {Name: "h2"}, {Name: "leaf1", IsSwitch: true}, {Name: "h3"}}
	p := FallbackLayout(nodes)
	if p["leaf1"].Y >= p["h1"].Y {
		t.Errorf("switch must be above hosts: %v", p)
	}
	if p["h1"].Y != p["h3"].Y || !(p["h1"].X < p["h2"].X && p["h2"].X < p["h3"].X) {
		t.Errorf("hosts must be one row in topology order: %v", p)
	}
	if p["leaf1"].X != p["h2"].X {
		t.Errorf("single switch should be centred over three hosts: %v", p)
	}
	q := FallbackLayout([]Node{{Name: "a"}, {Name: "b"}})
	if q["a"].Y != q["b"].Y || q["a"].Y > 100 {
		t.Errorf("hosts only: %v", q)
	}
}

func readLab(t *testing.T, id string) []byte {
	t.Helper()
	b, err := os.ReadFile(filepath.Join(labsDir, id, id+".clab.yml"))
	if err != nil {
		t.Fatal(err)
	}
	return b
}

func elements(t *testing.T, dash []byte) map[string]map[string]any {
	t.Helper()
	var d struct {
		Panels []struct {
			Options struct {
				Root struct {
					Elements []map[string]any `json:"elements"`
				} `json:"root"`
			} `json:"options"`
		} `json:"panels"`
	}
	if err := json.Unmarshal(dash, &d); err != nil {
		t.Fatal(err)
	}
	out := map[string]map[string]any{}
	for _, e := range d.Panels[0].Options.Root.Elements {
		out[e["name"].(string)] = e
	}
	return out
}

func TestAnnotationPositionWins(t *testing.T) {
	ann := `{"nodeAnnotations":[{"id":"h1","position":{"x":500,"y":400}}]}`
	b, err := Generate(Options{Lab: "x", PortSpeed: 1000, Topology: readLab(t, "m3-pfc-lossless"), Annotations: []byte(ann)})
	if err != nil {
		t.Fatal(err)
	}
	el := elements(t, b)
	pl := el["h1"]["placement"].(map[string]any)
	if pl["left"] != 440.0 || pl["top"] != 370.0 { // centre minus half the 120x60 box
		t.Errorf("h1 placement %v", pl)
	}
	if el["h2"]["placement"].(map[string]any)["top"] == 370.0 {
		t.Error("h2 should use the fallback layout")
	}
}

func asList(v any) []any {
	l, _ := v.([]any)
	return l
}

// Every bound field has exactly one query and names are unique; connection widths have min >= 4.
func TestFieldsUniqueAndBound(t *testing.T) {
	b, err := Generate(Options{Lab: "m4", PortSpeed: 200, Topology: readLab(t, "m4-pfc-failure-modes")})
	if err != nil {
		t.Fatal(err)
	}
	var d struct {
		Panels []struct {
			Targets []struct {
				LegendFormat string `json:"legendFormat"`
			} `json:"targets"`
		} `json:"panels"`
	}
	_ = json.Unmarshal(b, &d)
	have := map[string]bool{}
	for _, tg := range d.Panels[0].Targets {
		if have[tg.LegendFormat] {
			t.Errorf("duplicate field %s", tg.LegendFormat)
		}
		have[tg.LegendFormat] = true
	}
	bound := 0
	for name, e := range elements(t, b) {
		if txt, ok := e["config"].(map[string]any)["text"].(map[string]any); ok && txt["mode"] == "field" && !have[txt["field"].(string)] {
			t.Errorf("%s binds missing field %v", name, txt["field"])
		}
		for _, c := range asList(e["connections"]) {
			c := c.(map[string]any)
			if f, ok := c["color"].(map[string]any)["field"]; ok {
				bound++
				if !have[f.(string)] {
					t.Errorf("%s connection binds missing field %v", name, f)
				}
				if sz := c["size"].(map[string]any); sz["min"].(float64) < 4 {
					t.Errorf("connection width min %v < 4", sz["min"])
				}
			}
		}
	}
	if bound != 8 {
		t.Errorf("%d utilisation-bound connections, want 8", bound)
	}
}

// No arrowheads, and the links meeting one switch side land on distinct anchors.
func TestNoArrowsSpreadAnchors(t *testing.T) {
	b, err := Generate(Options{Lab: "m3", PortSpeed: 1000, Topology: readLab(t, "m3-pfc-lossless")})
	if err != nil {
		t.Fatal(err)
	}
	seen := map[float64]bool{}
	for _, name := range []string{"h1", "h2", "h3", "h4"} {
		c := asList(elements(t, b)[name]["connections"])[0].(map[string]any)
		if c["direction"] != "none" {
			t.Errorf("%s: direction %v, want none", name, c["direction"])
		}
		x := c["target"].(map[string]any)["x"].(float64)
		if seen[x] {
			t.Errorf("%s: leaf anchor x=%v reused", name, x)
		}
		seen[x] = true
	}
}

func TestHostHostLinkIsGrey(t *testing.T) {
	b, err := Generate(Options{Lab: "m0", PortSpeed: 1000, Topology: readLab(t, "m0-rdma-basics")})
	if err != nil {
		t.Fatal(err)
	}
	c := asList(elements(t, b)["h1"]["connections"])[0].(map[string]any)
	if col := c["color"].(map[string]any); col["fixed"] != grey || col["field"] != nil {
		t.Errorf("host-host connection not grey and unbound: %v", col)
	}
}

func TestGolden(t *testing.T) {
	for _, id := range []string{"m0-rdma-basics", "m1-lossy-roce", "m2-traffic-classes", "m3-pfc-lossless", "m4-pfc-failure-modes", "m5-ecn-dcqcn", "m6-ai-fabric-design", "m7-ai-traffic", "m8-iwarp-vs-roce", "m10-capstone-troubleshooting"} {
		t.Run(id, func(t *testing.T) {
			ann, err := os.ReadFile(filepath.Join(labsDir, id, id+".clab.yml.annotations.json"))
			if err != nil {
				t.Fatal(err)
			}
			got, err := Generate(Options{Lab: id, PortSpeed: 1000, Topology: readLab(t, id), Annotations: ann})
			if err != nil {
				t.Fatal(err)
			}
			p := filepath.Join("testdata", id+".golden.json")
			if *update {
				_ = os.MkdirAll("testdata", 0o755)
				if err := os.WriteFile(p, got, 0o644); err != nil {
					t.Fatal(err)
				}
			}
			want, err := os.ReadFile(p)
			if err != nil {
				t.Fatal(err)
			}
			if string(want) != string(got) {
				t.Errorf("%s differs from golden (run go test -update)", p)
			}
		})
	}
}
