// SPDX-License-Identifier: Apache-2.0

package main

import (
	"io/fs"

	"github.com/mirastacklabs-ai/clab-mira-rdma/gui"
)

// dashboards returns the Grafana dashboard JSON files embedded in the binary (the gui module).
func dashboards() fs.FS {
	sub, err := fs.Sub(gui.Dashboards, "grafana/dashboards")
	if err != nil {
		return nil
	}
	return sub
}
