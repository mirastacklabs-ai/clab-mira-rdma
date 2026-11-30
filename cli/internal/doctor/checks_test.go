// SPDX-License-Identifier: Apache-2.0

package doctor

import (
	"bytes"
	"compress/gzip"
	"errors"
	"strings"
	"testing"
	"testing/fstest"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/probe"
)

func file(s string) *fstest.MapFile { return &fstest.MapFile{Data: []byte(s)} }

func gz(t *testing.T, s string) *fstest.MapFile {
	t.Helper()
	var b bytes.Buffer
	w := gzip.NewWriter(&b)
	if _, err := w.Write([]byte(s)); err != nil {
		t.Fatal(err)
	}
	if err := w.Close(); err != nil {
		t.Fatal(err)
	}
	return &fstest.MapFile{Data: b.Bytes()}
}

func TestChecks(t *testing.T) {
	const bpfCfg = "CONFIG_BPF_SYSCALL=y\nCONFIG_XDP_SOCKETS=y\n"
	tests := []struct {
		name  string
		check string
		setup func(t *testing.T, f *fake)
		want  Status
	}{
		{"os linux", "os", nil, Pass},
		{"os darwin", "os", func(_ *testing.T, f *fake) { f.goos = "darwin" }, Fail},

		{"kernel ok", "kernel.version", nil, Pass},
		{"kernel newer", "kernel.version", func(_ *testing.T, f *fake) { f.release = "6.14.2" }, Pass},
		{"kernel major 7", "kernel.version", func(_ *testing.T, f *fake) { f.release = "7.0.0" }, Pass},
		{"kernel old", "kernel.version", func(_ *testing.T, f *fake) { f.release = "6.5.0-generic" }, Fail},
		{"kernel 5.x", "kernel.version", func(_ *testing.T, f *fake) { f.release = "5.15.0" }, Fail},
		{"kernel garbage", "kernel.version", func(_ *testing.T, f *fake) { f.release = "weird" }, Fail},
		{"kernel uname err", "kernel.version", func(_ *testing.T, f *fake) { f.relErr = errors.New("boom") }, Fail},

		{"rxe loaded", "kernel.module.rdma_rxe", nil, Pass},
		{"rxe available in dep", "kernel.module.rdma_rxe", func(_ *testing.T, f *fake) {
			delete(f.fsys, "sys/module/rdma_rxe/x")
			f.fsys["lib/modules/6.8.0-45-generic/modules.dep"] = file(
				"kernel/drivers/infiniband/sw/rxe/rdma_rxe.ko.zst: kernel/net/ipv6/ip6_udp_tunnel.ko.zst\n")
		}, Warn},
		{"siw builtin", "kernel.module.siw", func(_ *testing.T, f *fake) {
			delete(f.fsys, "sys/module/siw/x")
			f.fsys["lib/modules/6.8.0-45-generic/modules.builtin"] = file("kernel/drivers/infiniband/sw/siw/siw.ko\n")
		}, Pass},
		{"siw absent", "kernel.module.siw", func(_ *testing.T, f *fake) {
			delete(f.fsys, "sys/module/siw/x")
			f.fsys["lib/modules/6.8.0-45-generic/modules.dep"] = file("kernel/drivers/other/foo.ko: \n")
		}, Fail},
		{"siw no modules files", "kernel.module.siw", func(_ *testing.T, f *fake) { delete(f.fsys, "sys/module/siw/x") }, Fail},
		{"rxe name prefix not matched", "kernel.module.rdma_rxe", func(_ *testing.T, f *fake) {
			delete(f.fsys, "sys/module/rdma_rxe/x")
			f.fsys["lib/modules/6.8.0-45-generic/modules.dep"] = file("kernel/x/rdma_rxe_extra.ko: \n")
		}, Fail},

		{"netns symbol found", "kernel.rxe_netns", nil, Pass},
		{"netns second symbol", "kernel.rxe_netns", func(_ *testing.T, f *fake) {
			f.fsys["proc/kallsyms"] = file("0 t foo\n0 T rxe_ns_pernet_sk4 [rdma_rxe]\n")
		}, Pass},
		{"netns old kernel", "kernel.rxe_netns", func(_ *testing.T, f *fake) {
			f.fsys["proc/kallsyms"] = file("0 T other_sym\n")
		}, Warn},
		{"netns 7.0 no symbol", "kernel.rxe_netns", func(_ *testing.T, f *fake) {
			f.release = "7.0.3"
			f.fsys["proc/kallsyms"] = file("0 T other_sym\n")
		}, Warn},
		{"netns 7.3 not loaded", "kernel.rxe_netns", func(_ *testing.T, f *fake) {
			f.release = "7.3.6-070306-generic"
			delete(f.fsys, "sys/module/rdma_rxe/x")
			f.fsys["proc/kallsyms"] = file("0 T other_sym\n")
		}, Warn},
		{"netns 7.3 loaded no symbol", "kernel.rxe_netns", func(_ *testing.T, f *fake) {
			f.release = "7.3.6"
			f.fsys["proc/kallsyms"] = file("0 T other_sym\n")
		}, Warn},
		{"netns no kallsyms", "kernel.rxe_netns", func(_ *testing.T, f *fake) { delete(f.fsys, "proc/kallsyms") }, Warn},

		{"xdp ok", "kernel.af_xdp", nil, Pass},
		{"xdp unsupported", "kernel.af_xdp", func(_ *testing.T, f *fake) { f.sock = probe.ErrAddrFamilyUnsupported }, Fail},
		{"xdp denied", "kernel.af_xdp", func(_ *testing.T, f *fake) { f.sock = probe.ErrPermission }, Warn},
		{"xdp other error", "kernel.af_xdp", func(_ *testing.T, f *fake) { f.sock = errors.New("x") }, Fail},

		{"ebpf boot config", "kernel.ebpf", nil, Pass},
		{"ebpf proc config.gz", "kernel.ebpf", func(t *testing.T, f *fake) {
			delete(f.fsys, "boot/config-6.8.0-45-generic")
			f.fsys["proc/config.gz"] = gz(t, bpfCfg)
		}, Pass},
		{"ebpf missing xdp", "kernel.ebpf", func(_ *testing.T, f *fake) {
			f.fsys["boot/config-6.8.0-45-generic"] = file("CONFIG_BPF_SYSCALL=y\n# CONFIG_XDP_SOCKETS is not set\n")
		}, Fail},
		{"ebpf no config", "kernel.ebpf", func(_ *testing.T, f *fake) { delete(f.fsys, "boot/config-6.8.0-45-generic") }, Warn},
		{"ebpf corrupt gz falls back", "kernel.ebpf", func(_ *testing.T, f *fake) {
			f.fsys["proc/config.gz"] = file("not gzip")
		}, Pass},
		{"ebpf no bpffs", "kernel.ebpf", func(_ *testing.T, f *fake) { delete(f.fsys, "sys/fs/bpf/x") }, Warn},

		{"docker present", "tool.docker", nil, Pass},
		{"docker missing", "tool.docker", func(_ *testing.T, f *fake) { f.tools["docker"] = false }, Fail},
		{"clab missing", "tool.containerlab", func(_ *testing.T, f *fake) { f.tools["containerlab"] = false }, Warn},
		{"rdma missing", "tool.rdma", func(_ *testing.T, f *fake) { f.tools["rdma"] = false }, Warn},

		{"mem 4G", "resources.memory", func(_ *testing.T, f *fake) { f.mem = 4 << 30 }, Fail},
		{"mem just under 7.5G", "resources.memory", func(_ *testing.T, f *fake) { f.mem = 15<<29 - 1 }, Fail},
		{"mem 8G VM reports 7.6G", "resources.memory", func(_ *testing.T, f *fake) { f.mem = 76 << 30 / 10 }, Warn},
		{"mem just under 15G", "resources.memory", func(_ *testing.T, f *fake) { f.mem = 15<<30 - 1 }, Warn},
		{"mem 16G VM reports 15.6G", "resources.memory", func(_ *testing.T, f *fake) { f.mem = 156 << 30 / 10 }, Pass},
		{"mem 16G", "resources.memory", nil, Pass},
		{"mem error", "resources.memory", func(_ *testing.T, f *fake) { f.memErr = errors.New("x") }, Fail},
		{"cpu 2", "resources.cpu", func(_ *testing.T, f *fake) { f.cpus = 2 }, Fail},
		{"cpu 4", "resources.cpu", func(_ *testing.T, f *fake) { f.cpus = 4 }, Warn},
		{"cpu 7", "resources.cpu", func(_ *testing.T, f *fake) { f.cpus = 7 }, Warn},
		{"cpu 8", "resources.cpu", nil, Pass},
	}
	byID := map[string]Check{}
	for _, c := range Checks() {
		byID[c.ID] = c
	}
	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			f := healthy()
			if tc.setup != nil {
				tc.setup(t, f)
			}
			c, ok := byID[tc.check]
			if !ok {
				t.Fatalf("unknown check %s", tc.check)
			}
			got := c.Run(f)
			if got.Status != tc.want {
				t.Errorf("status = %s (%s), want %s", got.Status, got.Detail, tc.want)
			}
			if got.Status != Pass && got.Detail == "" {
				t.Error("non-PASS result needs a detail")
			}
		})
	}
}

func TestFixHints(t *testing.T) {
	f := healthy()
	delete(f.fsys, "sys/module/siw/x")
	if got := moduleCheck("siw")(f).Fix; got != "Ubuntu: sudo apt-get install linux-modules-extra-$(uname -r)" {
		t.Errorf("fix = %q", got)
	}
	f.fsys["lib/modules/6.8.0-45-generic/modules.dep"] = file("kernel/a/siw.ko: \n")
	if got := moduleCheck("siw")(f).Fix; got != "sudo modprobe siw" {
		t.Errorf("fix = %q", got)
	}
}

func TestRxeNetnsMessages(t *testing.T) {
	cases := []struct {
		name        string
		setup       func(f *fake)
		detail, fix string
	}{
		{"pass", nil, "rxe is netns-aware", ""},
		{"old kernel", func(f *fake) { f.fsys["proc/kallsyms"] = file("0 T x\n") },
			"kernel < 7.1: rxe can't pass traffic between containers; siw labs only",
			"use the mira VM kernel (vm/colima) or a Linux kernel >= 7.1"},
		{"not loaded", func(f *fake) {
			f.release = "7.3.6"
			delete(f.fsys, "sys/module/rdma_rxe/x")
			delete(f.fsys, "proc/kallsyms")
		}, "load rdma_rxe to verify", "sudo modprobe rdma_rxe"},
		{"unverified", func(f *fake) { f.release = "7.1.0"; delete(f.fsys, "proc/kallsyms") }, "unverified", ""},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			f := healthy()
			if tc.setup != nil {
				tc.setup(f)
			}
			got := checkRxeNetns(f)
			if got.Detail != tc.detail || (tc.fix != "" && got.Fix != tc.fix) {
				t.Errorf("got %q / %q", got.Detail, got.Fix)
			}
			if got.Status == Fail {
				t.Error("must never FAIL")
			}
		})
	}
}

func TestModuleBuiltinHasNoFix(t *testing.T) {
	f := healthy()
	delete(f.fsys, "sys/module/siw/x")
	f.fsys["lib/modules/6.8.0-45-generic/modules.builtin"] = file("kernel/drivers/infiniband/sw/siw/siw.ko\n")
	if got := moduleCheck("siw")(f); got.Detail != "built-in" || got.Fix != "" {
		t.Errorf("got %+v", got)
	}
}

func TestEBPFWarnSurfacesErrors(t *testing.T) {
	f := healthy()
	delete(f.fsys, "boot/config-6.8.0-45-generic")
	f.fsys["proc/config.gz"] = file("not gzip")
	got := checkEBPF(f)
	if got.Status != Warn || !strings.Contains(got.Detail, "/proc/config.gz") || !strings.Contains(got.Detail, "unexpected EOF") {
		t.Errorf("gzip err not surfaced: %+v", got)
	}
	f = healthy()
	delete(f.fsys, "boot/config-6.8.0-45-generic")
	f.relErr = errors.New("uname boom")
	got = checkEBPF(f)
	if got.Status != Warn || !strings.Contains(got.Detail, "uname boom") {
		t.Errorf("uname err not surfaced: %+v", got)
	}
}

func TestRunHealthy(t *testing.T) {
	rep := Run(healthy())
	if rep.Summary.Pass != len(Checks()) {
		t.Errorf("summary = %+v, want all pass", rep.Summary)
	}
}

func TestRunDarwinSkipsRest(t *testing.T) {
	f := newFake()
	f.goos = "darwin"
	rep := Run(f)
	if rep.Checks[0].Status != Fail || rep.Checks[0].Fix != "run labs inside the mira Colima VM: `colima ssh -p mira -- mira doctor`" {
		t.Errorf("os result = %+v", rep.Checks[0])
	}
	want := Summary{Fail: 1, Skip: len(Checks()) - 1}
	if rep.Summary != want {
		t.Errorf("summary = %+v, want %+v", rep.Summary, want)
	}
	for _, r := range rep.Checks[1:] {
		if r.Status != Skip || r.ID == "" || r.Name == "" {
			t.Errorf("result %+v should be SKIP with id/name", r)
		}
	}
}
