// SPDX-License-Identifier: Apache-2.0

// Command mira-ibfab generates ibsim net files (and OpenSM root_guids files) for fat-tree and dragonfly fabrics.
package main

import (
	"flag"
	"fmt"
	"io"
	"os"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/ibfab"
)

const usage = `usage:
  mira-ibfab fat-tree  --spines S --leaves L --hcas-per-leaf H [--net FILE] [--root-guids FILE]
  mira-ibfab dragonfly --groups G --routers R --hosts-per-router H [--net FILE] [--root-guids FILE]

The net file goes to --net (default: stdout), the root_guids file to --root-guids (default: not written).
`

func main() {
	if err := run(os.Args[1:], os.Stdout); err != nil {
		fmt.Fprintln(os.Stderr, "mira-ibfab:", err)
		os.Exit(2)
	}
}

func run(args []string, stdout io.Writer) error {
	if len(args) == 0 {
		return fmt.Errorf("a subcommand is required\n%s", usage)
	}
	fs := flag.NewFlagSet(args[0], flag.ContinueOnError)
	netPath := fs.String("net", "", "net file to write (default stdout)")
	rootsPath := fs.String("root-guids", "", "root_guids file to write (default none)")
	var gen func() (*ibfab.Fabric, error)
	switch args[0] {
	case "fat-tree":
		s, l, h := fs.Int("spines", 2, "spine switches"), fs.Int("leaves", 4, "leaf switches"), fs.Int("hcas-per-leaf", 2, "HCAs per leaf")
		gen = func() (*ibfab.Fabric, error) { return ibfab.FatTree(*s, *l, *h) }
	case "dragonfly":
		g, r, h := fs.Int("groups", 3, "groups"), fs.Int("routers", 2, "routers per group"), fs.Int("hosts-per-router", 2, "hosts per router")
		gen = func() (*ibfab.Fabric, error) { return ibfab.Dragonfly(*g, *r, *h) }
	case "-h", "--help", "help":
		_, err := io.WriteString(stdout, usage)
		return err
	default:
		return fmt.Errorf("unknown subcommand %q\n%s", args[0], usage)
	}
	if err := fs.Parse(args[1:]); err != nil {
		return err
	}
	f, err := gen()
	if err != nil {
		return err
	}
	if *netPath == "" {
		if _, err := stdout.Write(f.Net()); err != nil {
			return err
		}
	} else if err := os.WriteFile(*netPath, f.Net(), 0o644); err != nil { //nolint:gosec // generated lab file, not a secret
		return err
	}
	if *rootsPath != "" {
		return os.WriteFile(*rootsPath, f.RootGUIDs(), 0o644) //nolint:gosec // generated lab file, not a secret
	}
	return nil
}
