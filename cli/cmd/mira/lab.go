// SPDX-License-Identifier: Apache-2.0

package main

import (
	"bufio"
	"context"
	"crypto/rand"
	"encoding/hex"
	"fmt"
	"io"
	"os"
	"os/signal"
	"path/filepath"
	"runtime"
	"strings"
	"syscall"
	"time"

	"github.com/spf13/cobra"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/course"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/lab"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/labspec"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/panel"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/runner"
	"github.com/mirastacklabs-ai/clab-mira-rdma/labs"
)

// newLab builds the `mira lab` command tree.
func newLab(out io.Writer, tty bool) *cobra.Command {
	var dockerContext string
	var noColor bool
	root := &cobra.Command{Use: "lab", Short: "Start, check and stop the RDMA labs"}
	root.PersistentFlags().StringVar(&dockerContext, "context", "", "docker context (default: $MIRA_DOCKER_CONTEXT, colima-mira on macOS)")
	root.PersistentFlags().BoolVar(&noColor, "no-color", false, "disable colored output")

	// engine is built per command run so flags and the environment are read late.
	engine := func() (*lab.Engine, error) {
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
			Out:       out, Color: tty && !noColor,
			Now: time.Now, Sleep: time.Sleep, Rand: randSuffix, Confirm: confirm,
		}, nil
	}
	// run wraps a command body: engine setup plus a context cancelled by SIGINT/SIGTERM.
	run := func(f func(ctx context.Context, e *lab.Engine) error) func(*cobra.Command, []string) error {
		return func(*cobra.Command, []string) error {
			e, err := engine()
			if err != nil {
				return err
			}
			ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
			defer stop()
			go func() { <-ctx.Done(); stop() }() // after the first signal a second Ctrl-C kills the process
			return f(ctx, e)
		}
	}

	var asJSON, apply, yes, force bool
	var task, checkID string

	list := &cobra.Command{Use: "list", Short: "List the available labs", Args: cobra.NoArgs,
		RunE: run(func(_ context.Context, e *lab.Engine) error { return lab.WriteList(out, e.Labs, asJSON) })}
	list.Flags().BoolVar(&asJSON, "json", false, "emit JSON")

	var name string
	var noTelemetry bool
	start := &cobra.Command{Use: "start <lab>", Short: "Deploy a lab and wait until it is ready", Args: cobra.ExactArgs(1),
		RunE: func(c *cobra.Command, args []string) error {
			return run(func(ctx context.Context, e *lab.Engine) error {
				e.Telemetry.Enabled = !noTelemetry // only start enables it; verify never does (D66)
				return e.Start(ctx, args[0], name)
			})(c, args)
		}}
	start.Flags().BoolVar(&noTelemetry, "no-telemetry", false, "do not add the VictoriaMetrics and Grafana nodes")
	start.Flags().StringVar(&name, "name", "", "containerlab name (default mira-<lab-id>)")

	status := &cobra.Command{Use: "status", Short: "Show the active lab and its containers", Args: cobra.NoArgs,
		RunE: run(func(ctx context.Context, e *lab.Engine) error {
			if asJSON {
				return e.WriteStatusJSON(out)
			}
			return e.Status(ctx)
		})}
	status.Flags().BoolVar(&asJSON, "json", false, "emit JSON (lab, tasks, last check results, hints revealed)")

	var port int
	var noOpen bool
	panelCmd := &cobra.Command{Use: "panel", Short: "Serve the local lab panel (tasks, checks, hints, live topology)", Args: cobra.NoArgs,
		Long: "Serve the local lab panel on 127.0.0.1. It is meant for a single-user machine: any local user can reach the port.",
		RunE: run(func(ctx context.Context, e *lab.Engine) error {
			if port < 1024 || port > 65535 {
				return fmt.Errorf("--port %d: use a port between 1024 and 65535", port)
			}
			if _, err := e.StatusDoc(); err != nil {
				return err
			}
			return panel.Serve(ctx, panel.EngineBackend{E: e}, port, func(url string) {
				_, _ = fmt.Fprintf(out, "Lab panel on %s (127.0.0.1 only; Ctrl-C to stop)\n", url)
				if !noOpen {
					panel.OpenBrowser(url)
				}
			})
		})}
	panelCmd.Flags().IntVar(&port, "port", 13100, "port on 127.0.0.1")
	panelCmd.Flags().BoolVar(&noOpen, "no-open", false, "do not open the browser")

	check := &cobra.Command{Use: "check", Short: "Run the lab checks", Args: cobra.NoArgs,
		RunE: run(func(ctx context.Context, e *lab.Engine) error {
			l, rs, err := e.Check(ctx, task)
			if err != nil {
				return err
			}
			if asJSON {
				err = lab.WriteResultsJSON(out, l, rs)
			} else {
				err = lab.WriteResults(out, l, rs, e.Color)
			}
			if err != nil {
				return err
			}
			if !lab.AllPass(rs) {
				return exitError{1}
			}
			return nil
		})}
	check.Flags().BoolVar(&asJSON, "json", false, "emit JSON")
	check.Flags().StringVar(&task, "task", "", "only run the checks of this task")

	hint := &cobra.Command{Use: "hint", Short: "Reveal the next hint for the first failing check", Args: cobra.NoArgs,
		RunE: run(func(ctx context.Context, e *lab.Engine) error { return e.Hint(ctx, checkID) })}
	hint.Flags().StringVar(&checkID, "check", "", "hint for this check id instead of the first failing one")

	reset := &cobra.Command{Use: "reset", Short: "Redeploy the active lab from scratch", Args: cobra.NoArgs,
		RunE: run(func(ctx context.Context, e *lab.Engine) error { return e.Reset(ctx) })}

	solution := &cobra.Command{Use: "solution", Short: "Print the worked solution (--apply runs it)", Args: cobra.NoArgs,
		RunE: run(func(ctx context.Context, e *lab.Engine) error { return e.Solution(ctx, apply, yes) })}
	solution.Flags().BoolVar(&apply, "apply", false, "run the solution steps in the lab")
	solution.Flags().BoolVar(&yes, "yes", false, "do not ask for confirmation")

	stop := &cobra.Command{Use: "stop", Short: "Destroy the active lab", Args: cobra.NoArgs,
		RunE: run(func(ctx context.Context, e *lab.Engine) error { return e.Stop(ctx, force) })}
	stop.Flags().BoolVar(&force, "force", false, "clear the state and files even if destroying the lab fails")

	var all, verbose bool
	verify := &cobra.Command{Use: "verify [lab]", Short: "Gate: deploy, check, solve, check, destroy", Hidden: true,
		Args: cobra.MaximumNArgs(1),
		RunE: func(c *cobra.Command, args []string) error {
			if all == (len(args) == 1) {
				return fmt.Errorf("give either a lab or --all")
			}
			return run(func(ctx context.Context, e *lab.Engine) error {
				e.Verbose = verbose
				sel := e.Labs
				if !all {
					l, err := labspec.Find(e.Labs, args[0])
					if err != nil {
						return err
					}
					sel = []*labspec.Lab{l}
				}
				failed := false
				for _, l := range sel {
					if err := e.Verify(ctx, l); err != nil {
						failed = true
						_, _ = fmt.Fprintf(out, "FAIL  %s: %v\n", l.ID, err)
					} else {
						_, _ = fmt.Fprintf(out, "PASS  %s\n", l.ID)
					}
					if ctx.Err() != nil {
						break
					}
				}
				if failed || ctx.Err() != nil {
					return exitError{1}
				}
				return nil
			})(c, args)
		}}
	verify.Flags().BoolVar(&verbose, "verbose", false, "print the duration of every phase and step")
	verify.Flags().BoolVar(&all, "all", false, "verify every lab")

	root.AddCommand(list, start, status, panelCmd, check, hint, reset, solution, stop, verify)
	return root
}

func randSuffix() string {
	b := make([]byte, 3)
	_, _ = rand.Read(b)
	return hex.EncodeToString(b)
}

func confirm(prompt string) bool {
	fmt.Fprint(os.Stderr, prompt)
	line, _ := bufio.NewReader(os.Stdin).ReadString('\n')
	return strings.HasPrefix(strings.ToLower(strings.TrimSpace(line)), "y")
}
