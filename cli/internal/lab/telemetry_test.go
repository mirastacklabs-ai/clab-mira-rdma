// SPDX-License-Identifier: Apache-2.0

package lab

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"testing/fstest"
)

func telemetryHarness(t *testing.T, enabled bool) (*harness, *[]string) {
	t.Helper()
	h := newHarness(t)
	var probed []string
	h.e.Context = "colima-mira"
	h.e.Telemetry = TelemetryConfig{Enabled: enabled, Getenv: func(string) string { return "" },
		Dashboards: fstest.MapFS{"fabric.json": {Data: []byte("{}")}},
		Health:     func(_ context.Context, url string) error { probed = append(probed, url); return nil }}
	return h, &probed
}

func hasTelemetryNodes(topo string) bool {
	return strings.Contains(topo, "\n    vm:\n") && strings.Contains(topo, "\n    grafana:\n")
}

func TestStartWithTelemetry(t *testing.T) {
	h, probed := telemetryHarness(t, true)
	ctx := context.Background()
	if err := h.e.Start(ctx, "t0", ""); err != nil {
		t.Fatal(err)
	}
	if !hasTelemetryNodes(h.clab.topos[0]) || !strings.Contains(h.clab.topos[0], "127.0.0.1:13000:3000") {
		t.Fatalf("topology lacks telemetry nodes:\n%s", h.clab.topos[0])
	}
	if len(*probed) != 1 || (*probed)[0] != "http://127.0.0.1:13000" || !strings.Contains(h.out.String(), "Grafana: http://127.0.0.1:13000") {
		t.Fatalf("probed %v out %q", *probed, h.out.String())
	}
	st, _ := h.e.Store.Load()
	a := st.Active["colima-mira"]
	if !a.Telemetry || a.GrafanaURL != "http://127.0.0.1:13000" {
		t.Fatalf("state %+v", a)
	}
	dir := h.e.dir(a.Name)
	for _, f := range []string{"telemetry/scrape.yml", "telemetry/grafana/dashboards/fabric.json"} {
		if _, err := os.Stat(filepath.Join(dir, f)); err != nil {
			t.Error(err)
		}
	}
	// reset keeps telemetry; stop removes everything.
	if err := h.e.Reset(ctx); err != nil {
		t.Fatal(err)
	}
	if !hasTelemetryNodes(h.clab.topos[len(h.clab.topos)-1]) {
		t.Error("reset dropped the telemetry nodes")
	}
	if err := h.e.Stop(ctx, false); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(dir); !os.IsNotExist(err) {
		t.Errorf("lab dir remains: %v", err)
	}
}

func TestStartNoTelemetry(t *testing.T) {
	h, probed := telemetryHarness(t, false)
	if err := h.e.Start(context.Background(), "t0", ""); err != nil {
		t.Fatal(err)
	}
	if hasTelemetryNodes(h.clab.topos[0]) || len(*probed) != 0 || strings.Contains(h.out.String(), "Grafana") {
		t.Fatalf("telemetry leaked into a --no-telemetry start:\n%s", h.clab.topos[0])
	}
	st, _ := h.e.Store.Load()
	if a := st.Active["colima-mira"]; a.Telemetry || a.GrafanaURL != "" {
		t.Fatalf("state %+v", a)
	}
}

func TestVerifyNeverAddsTelemetry(t *testing.T) {
	h, probed := telemetryHarness(t, true) // even with Enabled set, verify must not inject (D66)
	if err := h.e.Verify(context.Background(), h.e.Labs[0]); err != nil {
		t.Fatal(err)
	}
	if len(h.clab.topos) != 1 || strings.Contains(h.clab.topos[0], "vm:") || strings.Contains(h.clab.topos[0], "grafana") || len(*probed) != 0 {
		t.Fatalf("verify topology has telemetry:\n%v", h.clab.topos)
	}
}

func TestGrafanaWarningNeverFailsStart(t *testing.T) {
	h, _ := telemetryHarness(t, true)
	h.e.Telemetry.Health = func(context.Context, string) error { return errors.New("refused") }
	if err := h.e.Start(context.Background(), "t0", ""); err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(h.out.String(), "warning: Grafana did not answer") {
		t.Fatalf("out %q", h.out.String())
	}
}

func TestOldStateStillLoads(t *testing.T) {
	h := newHarness(t)
	old := `{"active":{"ctx":{"lab":"t0","name":"mira-t0","context":"ctx","started":"2026-01-01T00:00:00Z"}}}`
	if err := os.WriteFile(h.e.Store.Path, []byte(old), 0o644); err != nil {
		t.Fatal(err)
	}
	st, err := h.e.Store.Load()
	if err != nil || st.Active["ctx"].Telemetry {
		t.Fatalf("%v %+v", err, st)
	}
}
