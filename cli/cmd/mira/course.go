// SPDX-License-Identifier: Apache-2.0

package main

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"os"
	"os/signal"
	"strings"
	"syscall"

	"github.com/spf13/cobra"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/course"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/lab"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/labspec"
)

// courseBackend is what the course commands need from the lab engine (a fake in tests).
type courseBackend interface {
	Labs() []*labspec.Lab
	Progress() (*course.Progress, error)
	Resume(ctx context.Context, labID string, telemetry bool) (string, error)
	RedoTask(ctx context.Context, task string) error
	ForgetProgress(ctx context.Context, labID string) error
	// ActiveLab is the id of the lab that is running now (after Resume: the one it started).
	ActiveLab() (string, error)
	Confirm(prompt string) bool
}

type engineBackend struct{ *lab.Engine }

// Resume starts the lab with or without the telemetry nodes, like `mira lab start` (only Start reads the flag).
func (b engineBackend) Resume(ctx context.Context, labID string, telemetry bool) (string, error) {
	b.Telemetry.Enabled = telemetry
	return b.Engine.Resume(ctx, labID)
}
func (b engineBackend) Labs() []*labspec.Lab { return b.Engine.Labs }
func (b engineBackend) Progress() (*course.Progress, error) {
	if b.Engine.Progress == nil {
		return course.NewProgress(), nil
	}
	return b.Engine.Progress.Load()
}
func (b engineBackend) ActiveLab() (string, error) {
	d, err := b.StatusDoc()
	if err != nil {
		return "", err
	}
	return d.Lab, nil
}
func (b engineBackend) Confirm(p string) bool { return b.Engine.Confirm != nil && b.Engine.Confirm(p) }

// newCourse builds the `mira course` command tree on the real engine.
func newCourse(out io.Writer, tty bool) *cobra.Command {
	var dockerContext string
	var noColor bool
	return newCourseWith(out, func() (courseBackend, error) {
		e, err := newEngine(out, dockerContext, tty && !noColor)
		if err != nil {
			return nil, err
		}
		return engineBackend{e}, nil
	}, func(root *cobra.Command) {
		root.PersistentFlags().StringVar(&dockerContext, "context", "", "docker context (default: $MIRA_DOCKER_CONTEXT, colima-mira on macOS)")
		root.PersistentFlags().BoolVar(&noColor, "no-color", false, "disable colored output")
	})
}

func newCourseWith(out io.Writer, backend func() (courseBackend, error), flags func(*cobra.Command)) *cobra.Command {
	var asJSON, yes, noTelemetry bool
	var format, outFile string

	// run builds the backend and a context cancelled by SIGINT/SIGTERM.
	run := func(f func(ctx context.Context, b courseBackend, args []string) error) func(*cobra.Command, []string) error {
		return func(_ *cobra.Command, args []string) error {
			b, err := backend()
			if err != nil {
				return err
			}
			ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
			defer stop()
			return f(ctx, b, args)
		}
	}

	root := &cobra.Command{Use: "course", Short: "Show your progress through the RDMA course", Args: cobra.NoArgs,
		RunE: run(func(_ context.Context, b courseBackend, _ []string) error {
			p, err := b.Progress()
			if err != nil {
				return err
			}
			m := course.BuildMap(b.Labs(), p)
			if asJSON {
				enc := json.NewEncoder(out)
				enc.SetIndent("", "  ")
				return enc.Encode(m)
			}
			_, err = io.WriteString(out, courseText(m))
			return err
		})}
	root.Flags().BoolVar(&asJSON, "json", false, "emit JSON")
	if flags != nil {
		flags(root)
	}

	resume := &cobra.Command{Use: "resume [lab]", Short: "Start a lab and replay earlier tasks so you land on the current one", Args: cobra.MaximumNArgs(1),
		RunE: run(func(ctx context.Context, b courseBackend, args []string) error {
			id := ""
			if len(args) == 1 {
				id = args[0]
			}
			task, err := b.Resume(ctx, id, !noTelemetry)
			if err != nil {
				return err
			}
			active, err := b.ActiveLab()
			if err != nil {
				return err
			}
			return writeResumed(out, b.Labs(), active, task)
		})}

	resume.Flags().BoolVar(&noTelemetry, "no-telemetry", false, "do not add the VictoriaMetrics and Grafana nodes")

	redo := &cobra.Command{Use: "redo <task>", Short: "Reset the active lab and redo a task from a clean state", Args: cobra.ExactArgs(1),
		RunE: run(func(ctx context.Context, b courseBackend, args []string) error { return b.RedoTask(ctx, args[0]) })}

	export := &cobra.Command{Use: "export", Short: "Export a progress summary (markdown or JSON)", Args: cobra.NoArgs,
		RunE: run(func(_ context.Context, b courseBackend, _ []string) error {
			p, err := b.Progress()
			if err != nil {
				return err
			}
			m := course.BuildMap(b.Labs(), p)
			var data []byte
			switch format {
			case "md":
				data = []byte(course.ExportMarkdown(m, p))
			case "json":
				if data, err = course.ExportJSON(m, p); err != nil {
					return err
				}
			default:
				return fmt.Errorf("--format %q: use md or json", format)
			}
			if outFile != "" {
				return os.WriteFile(outFile, data, 0o644)
			}
			_, err = out.Write(data)
			return err
		})}
	export.Flags().StringVar(&format, "format", "md", "md or json")
	export.Flags().StringVarP(&outFile, "output", "o", "", "write to this file instead of stdout")

	forget := &cobra.Command{Use: "forget [lab]", Short: "Delete recorded progress for a lab (or for all labs)", Args: cobra.MaximumNArgs(1),
		RunE: run(func(ctx context.Context, b courseBackend, args []string) error {
			id, what := "", "ALL recorded course progress"
			if len(args) == 1 {
				id = args[0]
				what = "the recorded progress of " + id
			}
			if !yes && !b.Confirm("Delete "+what+"? This cannot be undone. [y/N] ") {
				_, err := fmt.Fprintln(out, "Nothing deleted.")
				return err
			}
			if err := b.ForgetProgress(ctx, id); err != nil {
				return err
			}
			_, err := fmt.Fprintf(out, "Deleted %s.\n", what)
			return err
		})}
	forget.Flags().BoolVar(&yes, "yes", false, "do not ask for confirmation")

	root.AddCommand(resume, redo, export, forget)
	return root
}

// writeResumed prints where a resume landed, on the lab that is now active.
func writeResumed(out io.Writer, labs []*labspec.Lab, labID, task string) error {
	if task == "" {
		_, err := fmt.Fprintf(out, "Resumed %s: every task is already done\n", labID)
		return err
	}
	for _, l := range labs {
		if l.ID != labID {
			continue
		}
		for _, t := range l.Tasks {
			if t.ID == task {
				_, err := fmt.Fprintf(out, "Resumed %s at %s: %s\n", l.ID, t.ID, t.Title)
				return err
			}
		}
	}
	_, err := fmt.Fprintf(out, "Resumed %s at %s\n", labID, task)
	return err
}

func courseText(m course.Map) string {
	var b strings.Builder
	fmt.Fprintf(&b, "Course: %d of %d labs done", m.Done, m.Total)
	if m.Hints > 0 {
		fmt.Fprintf(&b, ", %d hints used", m.Hints)
	}
	b.WriteString("\n\n")
	for _, l := range m.Labs {
		mark := "○"
		switch l.Status {
		case course.Done:
			mark = "✓"
		case course.InProgress:
			mark = "◐"
		}
		fmt.Fprintf(&b, "%-3s %s %-24s %s", l.Module, mark, l.ID, l.Title)
		if l.Status == course.InProgress {
			fmt.Fprintf(&b, " (%d/%d tasks", l.TasksDone, l.Tasks)
			if l.CurrentTask != "" {
				fmt.Fprintf(&b, ", at %s", l.CurrentTask)
			}
			b.WriteString(")")
		}
		if l.Assisted > 0 {
			b.WriteString(" ◆")
		}
		if len(l.RecommendedFirst) > 0 {
			fmt.Fprintf(&b, "  [recommended first: %s]", strings.Join(l.RecommendedFirst, ", "))
		}
		if l.Updated {
			b.WriteString("  [updated]")
		}
		b.WriteString("\n")
	}
	b.WriteString("\n✓ done  ◐ in progress  ○ not started  ◆ has assisted checks\n")
	return b.String()
}
