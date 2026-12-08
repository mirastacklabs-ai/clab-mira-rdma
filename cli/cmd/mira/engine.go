// SPDX-License-Identifier: Apache-2.0

package main

import (
	"fmt"
	"io"
	"os"
	"path/filepath"
	"runtime"
	"time"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/course"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/lab"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/labspec"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/runner"
	"github.com/mirastacklabs-ai/clab-mira-rdma/labs"
)

// newEngine builds the lab engine shared by `mira lab`, `mira course` and `mira mcp`. Flags and the environment are
// read when it is called, so build it per command run.
func newEngine(out io.Writer, dockerContext string, color bool) (*lab.Engine, error) {
	all, err := labspec.Load(labs.FS)
	if err != nil {
		return nil, fmt.Errorf("embedded labs are invalid: %w", err)
	}
	home, err := lab.ResolveHome(os.Getenv, runtime.GOOS)
	if err != nil {
		return nil, err
	}
	ctx := runner.ResolveContext(dockerContext, os.Getenv, runtime.GOOS)
	d := &runner.Docker{Context: ctx, ClabImage: runner.ClabImage(os.Getenv), HostImage: runner.HostImage(version, os.Getenv),
		SwitchImage: runner.SwitchImage(version, os.Getenv), IbsimImage: runner.IbsimImage(version, os.Getenv), PortSpeed: runner.PortSpeed(ctx, os.Getenv),
		TimeScale: runner.TimeScale(ctx, os.Getenv), StallMs: runner.StallMs(ctx, os.Getenv)}
	return &lab.Engine{
		Labs: all, Exec: d, Clab: d, Store: lab.Store{Path: filepath.Join(home, "state.json")}, Progress: &course.File{Path: filepath.Join(home, "progress.json")}, Home: home, Context: ctx,
		Telemetry: lab.TelemetryConfig{Getenv: os.Getenv, Dashboards: dashboards()},
		Out:       out, Color: color,
		Now: time.Now, Sleep: time.Sleep, Rand: randSuffix, Confirm: confirm,
	}, nil
}
