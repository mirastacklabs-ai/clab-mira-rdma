// SPDX-License-Identifier: Apache-2.0

package gui

import (
	"encoding/json"
	"regexp"
	"strings"
	"testing"
)

// allowedMetrics is the metric allowlist. Sources: swd/mira-swd/src/metrics.rs (switch, `mira_*`)
// and docs/specs/p5-observability.md section 3 (host exporter, `mira_host_*`; the interface
// family expands from mira_host_if_{rx,tx}_{bytes,packets}_total).
var allowedMetrics = map[string]bool{}

func init() {
	for _, m := range strings.Fields(`
mira_buffer_pool_size_bytes mira_buffer_pool_used_bytes mira_buffer_pool_watermark_bytes
mira_dp_loop_busy_total mira_dp_loop_idle_total mira_neigh_miss_total
mira_pause_duration_seconds_total mira_pfc_rx_total mira_pfc_tx_total
mira_pfcwd_drop_bytes_total mira_pfcwd_drop_packets_total mira_pfcwd_restorations_total
mira_pfcwd_stormed mira_pfcwd_storms_total
mira_pg_headroom_bytes mira_pg_headroom_overflow_total mira_pg_reserved_bytes
mira_pg_shared_bytes mira_pg_watermark_bytes mira_pg_xoff
mira_port_drops_total mira_port_rx_bytes_total mira_port_rx_packets_total
mira_port_tx_bytes_total mira_port_tx_packets_total
mira_queue_depth_bytes mira_queue_drops_total mira_queue_ecn_marked_total
mira_queue_tx_bytes_total mira_queue_tx_packets_total
mira_host_cnp_sent_total mira_host_cnp_rx_total mira_host_cnp_suppressed_total
mira_host_rp_rate_cuts_total mira_host_rp_slots_full_total mira_host_np_ce_total
mira_host_rp_rate_bps mira_host_rp_target_bps mira_host_rp_alpha
mira_host_pfc_tx_total mira_host_pfc_rx_total mira_host_pfc_drops_total mira_host_pfc_enabled
mira_host_rdma_counter_total mira_host_exporter_source_up
mira_host_if_rx_bytes_total mira_host_if_tx_bytes_total
mira_host_if_rx_packets_total mira_host_if_tx_packets_total`) {
		allowedMetrics[m] = true
	}
}

var metricRe = regexp.MustCompile(`mira_\w+`)

type panel struct {
	ID         int             `json:"id"`
	Title      string          `json:"title"`
	Datasource json.RawMessage `json:"datasource"`
	Targets    []struct {
		Expr       string          `json:"expr"`
		Datasource json.RawMessage `json:"datasource"`
	} `json:"targets"`
}

type dashboard struct {
	UID        string `json:"uid"`
	Title      string `json:"title"`
	Refresh    string `json:"refresh"`
	Tags       []string
	Panels     []panel `json:"panels"`
	Templating struct {
		List []struct {
			Name       string          `json:"name"`
			Datasource json.RawMessage `json:"datasource"`
			Definition string          `json:"definition"`
		} `json:"list"`
	} `json:"templating"`
}

func isMiraVM(raw json.RawMessage) bool {
	var d struct{ Type, UID string }
	return json.Unmarshal(raw, &d) == nil && d.Type == "prometheus" && d.UID == "mira-vm"
}

func TestDashboards(t *testing.T) {
	files, err := Dashboards.ReadDir("grafana/dashboards")
	if err != nil || len(files) != 4 {
		t.Fatalf("want 4 dashboards, got %d (%v)", len(files), err)
	}
	uids, titles := map[string]bool{}, map[string]bool{}
	for _, f := range files {
		raw, _ := Dashboards.ReadFile("grafana/dashboards/" + f.Name())
		var d dashboard
		if err := json.Unmarshal(raw, &d); err != nil {
			t.Fatalf("%s: %v", f.Name(), err)
		}
		if d.UID == "" || d.Title == "" || uids[d.UID] || titles[d.Title] {
			t.Errorf("%s: missing or duplicate uid/title (%q, %q)", f.Name(), d.UID, d.Title)
		}
		uids[d.UID], titles[d.Title] = true, true
		if d.Refresh != "2s" || len(d.Panels) == 0 || len(d.Panels) > 12 {
			t.Errorf("%s: refresh %q, %d panels", f.Name(), d.Refresh, len(d.Panels))
		}
		for _, v := range d.Templating.List {
			if len(v.Datasource) > 0 && !isMiraVM(v.Datasource) {
				t.Errorf("%s: variable %s datasource %s", f.Name(), v.Name, v.Datasource)
			}
			for _, m := range metricRe.FindAllString(v.Definition, -1) {
				if !allowedMetrics[m] {
					t.Errorf("%s: variable %s uses unknown metric %s", f.Name(), v.Name, m)
				}
			}
		}
		for _, p := range d.Panels {
			if !isMiraVM(p.Datasource) {
				t.Errorf("%s panel %d: datasource %s", f.Name(), p.ID, p.Datasource)
			}
			if len(p.Targets) == 0 {
				t.Errorf("%s panel %d (%s): no targets", f.Name(), p.ID, p.Title)
			}
			for _, tg := range p.Targets {
				if !isMiraVM(tg.Datasource) {
					t.Errorf("%s panel %d: target datasource %s", f.Name(), p.ID, tg.Datasource)
				}
				for _, m := range metricRe.FindAllString(tg.Expr, -1) {
					if !allowedMetrics[m] {
						t.Errorf("%s panel %d: unknown metric %s", f.Name(), p.ID, m)
					}
				}
			}
		}
	}
}
