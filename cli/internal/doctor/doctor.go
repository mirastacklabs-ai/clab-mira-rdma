// SPDX-License-Identifier: Apache-2.0

// Package doctor checks whether a host can run the mira labs.
package doctor

import (
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/probe"
)

// Status is the outcome of a check.
type Status string

// Check outcomes.
const (
	Pass Status = "PASS"
	Warn Status = "WARN"
	Fail Status = "FAIL"
	Skip Status = "SKIP"
)

// Result is what one check reports.
type Result struct {
	ID     string `json:"id"`
	Name   string `json:"name"`
	Status Status `json:"status"`
	Detail string `json:"detail"`
	Fix    string `json:"fix"`
}

// Summary counts results by status.
type Summary struct {
	Pass int `json:"pass"`
	Warn int `json:"warn"`
	Fail int `json:"fail"`
	Skip int `json:"skip"`
}

// Report is the full doctor output (and the --json shape).
type Report struct {
	Checks  []Result `json:"checks"`
	Summary Summary  `json:"summary"`
}

// Check is a single named probe of the host.
type Check struct {
	ID   string
	Name string
	Run  func(p probe.Probe) Result
}

// Checks returns the checks in display order. The first one (os) gates the rest.
func Checks() []Check {
	return []Check{
		{"os", "Operating system", checkOS},
		{"kernel.version", "Kernel version", checkKernelVersion},
		{"kernel.module.rdma_rxe", "Soft-RoCE module (rdma_rxe)", moduleCheck("rdma_rxe")},
		{"kernel.module.siw", "Soft-iWARP module (siw)", moduleCheck("siw")},
		{"kernel.rxe_netns", "rxe network-namespace support", checkRxeNetns},
		{"kernel.af_xdp", "AF_XDP sockets", checkAFXDP},
		{"kernel.ebpf", "eBPF / XDP kernel config", checkEBPF},
		{"tool.docker", "docker", toolCheck("docker", true, "install Docker Engine: https://docs.docker.com/engine/install/")},
		{"tool.containerlab", "containerlab", toolCheck("containerlab", false, containerlabFix)},
		{"tool.rdma", "iproute2 rdma", toolCheck("rdma", false, "sudo apt-get install iproute2")},
		{"resources.memory", "Memory", checkMemory},
		{"resources.cpu", "CPUs", checkCPU},
	}
}

// Run executes all checks. If the OS check fails, the rest are skipped.
func Run(p probe.Probe) Report {
	var rep Report
	gated := false
	for _, c := range Checks() {
		var r Result
		if gated {
			r = Result{Status: Skip, Detail: "skipped: unsupported operating system"}
		} else {
			r = c.Run(p)
		}
		r.ID, r.Name = c.ID, c.Name
		if c.ID == "os" && r.Status == Fail {
			gated = true
		}
		rep.Checks = append(rep.Checks, r)
		switch r.Status {
		case Pass:
			rep.Summary.Pass++
		case Warn:
			rep.Summary.Warn++
		case Fail:
			rep.Summary.Fail++
		case Skip:
			rep.Summary.Skip++
		}
	}
	return rep
}
