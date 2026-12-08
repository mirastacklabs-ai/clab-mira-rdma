// SPDX-License-Identifier: Apache-2.0

// Command mira is the learner entry point for the clab-mira-rdma labs.
package main

import (
	"errors"
	"fmt"
	"io"
	"os"
	"runtime"

	"github.com/spf13/cobra"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/doctor"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/probe"
)

// Build metadata, injected with -ldflags "-X main.version=... -X main.commit=... -X main.date=...".
var (
	version = "dev"
	commit  = "none"
	date    = "unknown"
)

// exitError carries a process exit code out of a command.
type exitError struct{ code int }

func (e exitError) Error() string { return fmt.Sprintf("exit status %d", e.code) }

func main() {
	root := newRoot(probe.New(), os.Stdout, isTTY(os.Stdout))
	root.SetErr(os.Stderr)
	if err := root.Execute(); err != nil {
		var ee exitError
		if errors.As(err, &ee) {
			os.Exit(ee.code)
		}
		fmt.Fprintln(os.Stderr, "mira:", err)
		os.Exit(2)
	}
}

func isTTY(f *os.File) bool {
	st, err := f.Stat()
	return err == nil && st.Mode()&os.ModeCharDevice != 0 && os.Getenv("NO_COLOR") == ""
}

func newRoot(p probe.Probe, out io.Writer, tty bool) *cobra.Command {
	root := &cobra.Command{
		Use:           "mira",
		Short:         "Tools for the clab-mira-rdma RDMA labs",
		SilenceUsage:  true,
		SilenceErrors: true,
	}
	root.SetOut(out)
	root.AddCommand(newDoctor(p, out, tty), newVersion(out), newLab(out, tty), newCourse(out, tty), newMCP(out))
	root.AddCommand(newGenDocs(root))
	return root
}

func newDoctor(p probe.Probe, out io.Writer, tty bool) *cobra.Command {
	var asJSON, noColor bool
	cmd := &cobra.Command{
		Use:   "doctor",
		Short: "Check whether this machine can run the labs",
		Args:  cobra.NoArgs,
		RunE: func(*cobra.Command, []string) error {
			rep := doctor.Run(p)
			var err error
			if asJSON {
				err = doctor.WriteJSON(out, rep)
			} else {
				err = doctor.WriteTable(out, rep, tty && !noColor)
			}
			if err != nil {
				return err
			}
			if rep.Summary.Fail > 0 {
				return exitError{1}
			}
			return nil
		},
	}
	cmd.Flags().BoolVar(&asJSON, "json", false, "emit JSON")
	cmd.Flags().BoolVar(&noColor, "no-color", false, "disable colored output")
	return cmd
}

func newVersion(out io.Writer) *cobra.Command {
	return &cobra.Command{
		Use:   "version",
		Short: "Print the mira version",
		Args:  cobra.NoArgs,
		RunE: func(*cobra.Command, []string) error {
			// First line stays the bare version (scripts read it); the rest is build metadata.
			_, err := fmt.Fprintf(out, "%s\ncommit: %s\ndate: %s\ngo: %s\n", version, commit, date, runtime.Version())
			return err
		},
	}
}
