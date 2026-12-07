// SPDX-License-Identifier: Apache-2.0

// Command mira-host-exporter serves the Prometheus metrics of one mira-host on :9102 (spec P5 §3).
package main

import (
	"flag"
	"fmt"
	"net/http"
	"os"
	"time"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/hostexporter"
)

func main() {
	c := hostexporter.DefaultConfig()
	if v := os.Getenv("MIRA_RDMA_NETDEV"); v != "" {
		c.Interface = v
	}
	listen := flag.String("listen", ":9102", "address to serve /metrics on")
	flag.StringVar(&c.Interface, "if", c.Interface, "data interface (default $MIRA_RDMA_NETDEV or eth1)")
	flag.StringVar(&c.SocketPath, "rpd-socket", c.SocketPath, "mira-rpd control socket")
	flag.StringVar(&c.RdmaPath, "rdma", c.RdmaPath, "rdma (iproute2) binary, fallback for RDMA counters")
	flag.StringVar(&c.DcbPath, "mira-dcb", c.DcbPath, "mira-dcb binary")
	flag.StringVar(&c.SysRoot, "sys-root", c.SysRoot, "sysfs root")
	flag.StringVar(&c.RdmaDevFile, "rdma-dev-file", c.RdmaDevFile, "file naming this port's RDMA device")
	flag.DurationVar(&c.Timeout, "timeout", c.Timeout, "per-source timeout (max 1s)")
	flag.Parse()
	srv := &http.Server{
		Addr:              *listen,
		Handler:           hostexporter.Handler(c),
		ReadHeaderTimeout: 5 * time.Second,
		WriteTimeout:      10 * time.Second,
	}
	if err := srv.ListenAndServe(); err != nil {
		fmt.Fprintln(os.Stderr, "mira-host-exporter:", err)
		os.Exit(1)
	}
}
