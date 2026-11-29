// SPDX-License-Identifier: Apache-2.0

package doctor

import (
	"bufio"
	"bytes"
	"compress/gzip"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"path"
	"strconv"
	"strings"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/probe"
)

// MinKernel is the minimum supported kernel (major, minor).
const (
	MinKernelMajor = 6
	MinKernelMinor = 8
)

// rxeNetnsSymbols lists kallsyms symbols whose presence indicates a
// network-namespace-aware rxe. TODO(p0): confirm symbol from experiment.
var rxeNetnsSymbols = []string{"rxe_ns_init", "rxe_net_ns"}

const (
	containerlabFix = "docker run --rm -it --privileged --network host --pid host " +
		"-v /var/run/docker.sock:/var/run/docker.sock ghcr.io/srl-labs/clab containerlab ..."
	gib = 1 << 30
)

func checkOS(p probe.Probe) Result {
	if p.GOOS() == "linux" {
		return Result{Status: Pass, Detail: "linux"}
	}
	return Result{
		Status: Fail,
		Detail: fmt.Sprintf("%s is not supported; labs need a Linux kernel", p.GOOS()),
		Fix:    "run labs inside the mira Colima VM: `colima ssh -p mira -- mira doctor`",
	}
}

// parseRelease extracts major and minor from a uname release like "6.8.0-45-generic".
func parseRelease(rel string) (major, minor int, err error) {
	parts := strings.SplitN(rel, ".", 3)
	if len(parts) < 2 {
		return 0, 0, fmt.Errorf("cannot parse kernel release %q", rel)
	}
	if major, err = strconv.Atoi(parts[0]); err != nil {
		return 0, 0, fmt.Errorf("cannot parse kernel release %q", rel)
	}
	digits := parts[1]
	if i := strings.IndexFunc(digits, func(r rune) bool { return r < '0' || r > '9' }); i >= 0 {
		digits = digits[:i]
	}
	if minor, err = strconv.Atoi(digits); err != nil {
		return 0, 0, fmt.Errorf("cannot parse kernel release %q", rel)
	}
	return major, minor, nil
}

func checkKernelVersion(p probe.Probe) Result {
	rel, err := p.KernelRelease()
	if err != nil {
		return Result{Status: Fail, Detail: "uname failed: " + err.Error()}
	}
	major, minor, err := parseRelease(rel)
	if err != nil {
		return Result{Status: Fail, Detail: err.Error()}
	}
	want := fmt.Sprintf("%d.%d", MinKernelMajor, MinKernelMinor)
	if major < MinKernelMajor || (major == MinKernelMajor && minor < MinKernelMinor) {
		return Result{
			Status: Fail,
			Detail: fmt.Sprintf("%s (need >= %s)", rel, want),
			Fix:    "upgrade to a kernel >= " + want + " or use the mira VM image",
		}
	}
	return Result{Status: Pass, Detail: rel}
}

func moduleCheck(name string) func(probe.Probe) Result {
	return func(p probe.Probe) Result {
		fsys := p.FS()
		if exists(fsys, "sys/module/"+name) {
			return Result{Status: Pass, Detail: "loaded"}
		}
		rel, err := p.KernelRelease()
		if err != nil {
			return Result{Status: Fail, Detail: "uname failed: " + err.Error()}
		}
		for _, f := range []string{"modules.dep", "modules.builtin"} {
			if listsModule(fsys, path.Join("lib/modules", rel, f), name) {
				return Result{
					Status: Warn,
					Detail: "available but not loaded",
					Fix:    "sudo modprobe " + name,
				}
			}
		}
		return Result{
			Status: Fail,
			Detail: "not found for kernel " + rel,
			Fix:    "Ubuntu: sudo apt-get install linux-modules-extra-$(uname -r)",
		}
	}
}

// listsModule reports whether a modules.dep/modules.builtin file mentions the module.
func listsModule(fsys fs.FS, file, name string) bool {
	data, err := fs.ReadFile(fsys, file)
	if err != nil {
		return false
	}
	want := strings.ReplaceAll(name, "-", "_")
	sc := bufio.NewScanner(bytes.NewReader(data))
	for sc.Scan() {
		entry, _, _ := strings.Cut(sc.Text(), ":")
		base := path.Base(strings.TrimSpace(entry))
		base, _, _ = strings.Cut(base, ".ko")
		if strings.ReplaceAll(base, "-", "_") == want {
			return true
		}
	}
	return false
}

func checkRxeNetns(p probe.Probe) Result {
	unverified := Result{
		Status: Warn,
		Detail: "unverified: netns-aware rxe not confirmed on this kernel",
		Fix:    "labs need rxe per network namespace; use the mira VM image (pinned kernel) if labs fail to start",
	}
	data, err := fs.ReadFile(p.FS(), "proc/kallsyms")
	if err != nil {
		return unverified
	}
	sc := bufio.NewScanner(bytes.NewReader(data))
	sc.Buffer(make([]byte, 0, 64*1024), 1<<20)
	for sc.Scan() {
		fields := strings.Fields(sc.Text())
		if len(fields) < 3 {
			continue
		}
		for _, sym := range rxeNetnsSymbols {
			if fields[2] == sym {
				return Result{Status: Pass, Detail: "kernel exports " + sym}
			}
		}
	}
	return unverified
}

func checkAFXDP(p probe.Probe) Result {
	err := p.SocketProbe(probe.AFXDP)
	switch {
	case err == nil:
		return Result{Status: Pass, Detail: "socket(AF_XDP) succeeded"}
	case errors.Is(err, probe.ErrAddrFamilyUnsupported):
		return Result{
			Status: Fail,
			Detail: "AF_XDP not supported by this kernel",
			Fix:    "use a kernel built with CONFIG_XDP_SOCKETS=y",
		}
	case errors.Is(err, probe.ErrPermission):
		return Result{
			Status: Warn,
			Detail: "permission denied; could not verify",
			Fix:    "re-run as root: sudo mira doctor (needs CAP_NET_RAW)",
		}
	default:
		return Result{Status: Fail, Detail: "socket probe failed: " + err.Error()}
	}
}

func checkEBPF(p probe.Probe) Result {
	fsys := p.FS()
	cfg, src, err := readKernelConfig(p)
	if err != nil {
		return Result{
			Status: Warn,
			Detail: "kernel config not found (/proc/config.gz, /boot/config-*); could not verify",
			Fix:    "load the configs module (`sudo modprobe configs`) or install your kernel's config file",
		}
	}
	var missing []string
	for _, opt := range []string{"CONFIG_BPF_SYSCALL", "CONFIG_XDP_SOCKETS"} {
		if !cfg[opt] {
			missing = append(missing, opt)
		}
	}
	if len(missing) > 0 {
		return Result{
			Status: Fail,
			Detail: fmt.Sprintf("%s: %s not set to y", src, strings.Join(missing, ", ")),
			Fix:    "use a kernel built with " + strings.Join(missing, ", ") + "=y",
		}
	}
	if !exists(fsys, "sys/fs/bpf") {
		return Result{
			Status: Warn,
			Detail: "kernel config OK but /sys/fs/bpf is missing",
			Fix:    "sudo mount -t bpf bpf /sys/fs/bpf",
		}
	}
	return Result{Status: Pass, Detail: "BPF_SYSCALL and XDP_SOCKETS enabled; bpffs present"}
}

// readKernelConfig returns the set of options configured =y and the file it came from.
func readKernelConfig(p probe.Probe) (map[string]bool, string, error) {
	fsys := p.FS()
	var raw []byte
	var src string
	if f, err := fsys.Open("proc/config.gz"); err == nil {
		defer func() { _ = f.Close() }()
		zr, err := gzip.NewReader(f)
		if err == nil {
			raw, err = io.ReadAll(zr)
		}
		if err == nil {
			src = "/proc/config.gz"
		} else {
			raw = nil
		}
	}
	if src == "" {
		rel, err := p.KernelRelease()
		if err != nil {
			return nil, "", err
		}
		src = "/boot/config-" + rel
		if raw, err = fs.ReadFile(fsys, "boot/config-"+rel); err != nil {
			return nil, "", err
		}
	}
	cfg := map[string]bool{}
	for _, line := range strings.Split(string(raw), "\n") {
		if k, v, ok := strings.Cut(strings.TrimSpace(line), "="); ok && v == "y" {
			cfg[k] = true
		}
	}
	return cfg, src, nil
}

func toolCheck(bin string, required bool, fix string) func(probe.Probe) Result {
	return func(p probe.Probe) Result {
		if loc, err := p.LookPath(bin); err == nil {
			return Result{Status: Pass, Detail: loc}
		}
		st := Warn
		if required {
			st = Fail
		}
		return Result{Status: st, Detail: bin + " not found in PATH", Fix: fix}
	}
}

func checkMemory(p probe.Probe) Result {
	b, err := p.MemTotalBytes()
	if err != nil {
		return Result{Status: Fail, Detail: "cannot read memory size: " + err.Error()}
	}
	g := float64(b) / gib
	detail := fmt.Sprintf("%.1f GiB", g)
	switch {
	case b < 8*gib:
		return Result{Status: Fail, Detail: detail + " (need >= 8 GiB)", Fix: "give the machine/VM at least 8 GiB RAM (16 GiB recommended)"}
	case b < 16*gib:
		return Result{Status: Warn, Detail: detail + " (16 GiB recommended)", Fix: "larger labs may run out of memory; 16 GiB or more is recommended"}
	}
	return Result{Status: Pass, Detail: detail}
}

func checkCPU(p probe.Probe) Result {
	n := p.NumCPU()
	detail := fmt.Sprintf("%d CPUs", n)
	switch {
	case n < 4:
		return Result{Status: Fail, Detail: detail + " (need >= 4)", Fix: "give the machine/VM at least 4 CPUs (8 recommended)"}
	case n < 8:
		return Result{Status: Warn, Detail: detail + " (8 recommended)", Fix: "the AF_XDP switch is CPU-hungry; 8 or more CPUs is recommended"}
	}
	return Result{Status: Pass, Detail: detail}
}

func exists(fsys fs.FS, name string) bool {
	_, err := fs.Stat(fsys, name)
	return err == nil
}
