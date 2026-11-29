// SPDX-License-Identifier: Apache-2.0

package doctor

import (
	"errors"
	"io/fs"
	"testing/fstest"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/probe"
)

// fake is a fixture-backed probe.Probe; it never touches the real host.
type fake struct {
	goos    string
	fsys    fstest.MapFS
	release string
	relErr  error
	mem     uint64
	memErr  error
	cpus    int
	sock    error
	tools   map[string]bool
}

func newFake() *fake {
	return &fake{
		goos: "linux", fsys: fstest.MapFS{}, release: "6.8.0-45-generic",
		mem: 16 << 30, cpus: 8, tools: map[string]bool{},
	}
}

func (f *fake) GOOS() string                   { return f.goos }
func (f *fake) FS() fs.FS                      { return f.fsys }
func (f *fake) KernelRelease() (string, error) { return f.release, f.relErr }
func (f *fake) MemTotalBytes() (uint64, error) { return f.mem, f.memErr }
func (f *fake) NumCPU() int                    { return f.cpus }
func (f *fake) SocketProbe(family int) error   { return f.sock }
func (f *fake) LookPath(name string) (string, error) {
	if f.tools[name] {
		return "/usr/bin/" + name, nil
	}
	return "", errors.New("not found")
}

var _ probe.Probe = (*fake)(nil)

// healthy returns a fake host on which every check passes.
func healthy() *fake {
	f := newFake()
	f.fsys["sys/module/rdma_rxe/x"] = &fstest.MapFile{}
	f.fsys["sys/module/siw/x"] = &fstest.MapFile{}
	f.fsys["sys/fs/bpf/x"] = &fstest.MapFile{}
	f.fsys["proc/kallsyms"] = &fstest.MapFile{Data: []byte("0000 T rxe_ns_init\n")}
	f.fsys["boot/config-6.8.0-45-generic"] = &fstest.MapFile{Data: []byte("CONFIG_BPF_SYSCALL=y\nCONFIG_XDP_SOCKETS=y\n")}
	f.tools = map[string]bool{"docker": true, "containerlab": true, "rdma": true}
	return f
}
