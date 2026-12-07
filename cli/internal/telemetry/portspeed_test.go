// SPDX-License-Identifier: Apache-2.0

package telemetry

import (
	"os"
	"strings"
	"testing"
	"testing/fstest"
)

func TestWithPortSpeed(t *testing.T) {
	src, err := os.ReadFile("../../../gui/grafana/dashboards/fabric.json")
	if err != nil {
		t.Fatal(err)
	}
	if got := WithPortSpeed(src, "1000"); string(got) != string(src) {
		t.Error("default speed must leave the dashboard untouched")
	}
	if got := WithPortSpeed(src, "bad"); string(got) != string(src) {
		t.Error("invalid speed must leave the dashboard untouched")
	}
	got := string(WithPortSpeed(src, "200"))
	if !strings.Contains(got, `"query": "200"`) || strings.Contains(got, `"query": "1000"`) {
		t.Errorf("constant not replaced:\n%s", got[:min(len(got), 400)])
	}
	if !strings.Contains(got, "200 Mb/s sim = 80G") || strings.Contains(got, "1000 Mb/s sim") {
		t.Error("title scale text not replaced")
	}
	if !strings.Contains(string(src), `"query": "1000"`) {
		t.Fatal("source mutated")
	}
	if got := WithPortSpeed([]byte(`{"uid":"x"}`), "200"); string(got) != `{"uid":"x"}` {
		t.Error("dashboard without the variable must be untouched")
	}
}

func TestInjectWritesSpeedAndProvisioningDirs(t *testing.T) {
	src, _ := os.ReadFile("../../../gui/grafana/dashboards/fabric.json")
	topo, _ := os.ReadFile("../../../labs/m3-pfc-lossless/m3-pfc-lossless.clab.yml")
	dir := t.TempDir()
	if err := os.WriteFile(dir+"/t.clab.yml", topo, 0o644); err != nil {
		t.Fatal(err)
	}
	_, err := Inject(Options{Dir: dir, Topology: "t.clab.yml", Lab: "x", Context: "colima-mira",
		Dashboards: fstest.MapFS{"fabric.json": {Data: src}}, PortSpeed: "200"})
	if err != nil {
		t.Fatal(err)
	}
	b, _ := os.ReadFile(dir + "/telemetry/grafana/dashboards/fabric.json")
	if !strings.Contains(string(b), `"query": "200"`) {
		t.Error("written dashboard lacks the lab port speed")
	}
	for _, d := range []string{"plugins", "alerting"} {
		if fi, err := os.Stat(dir + "/telemetry/grafana/provisioning/" + d); err != nil || !fi.IsDir() {
			t.Errorf("provisioning/%s missing", d)
		}
	}
}
