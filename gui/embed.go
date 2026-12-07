// SPDX-License-Identifier: Apache-2.0

// Package gui embeds the Grafana dashboard bundles (fabric, lossless health, congestion control,
// per-flow) into the mira binary, which writes them into the lab's Grafana provisioning tree.
package gui

import "embed"

// Dashboards holds the dashboard JSON files under grafana/dashboards/.
//
//go:embed grafana/dashboards/*.json
var Dashboards embed.FS
