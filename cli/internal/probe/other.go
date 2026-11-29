// SPDX-License-Identifier: Apache-2.0

//go:build !linux

package probe

import (
	"errors"
	"io/fs"
	"os"
	"os/exec"
	"runtime"
)

var errUnsupported = errors.New("not supported on " + runtime.GOOS)

// Real is a stub for non-Linux hosts: doctor only reports the OS check there.
type Real struct{}

// New returns the stub probe.
func New() Probe { return Real{} }

// GOOS implements Probe.
func (Real) GOOS() string { return runtime.GOOS }

// FS implements Probe.
func (Real) FS() fs.FS { return os.DirFS("/") }

// KernelRelease implements Probe.
func (Real) KernelRelease() (string, error) { return "", errUnsupported }

// MemTotalBytes implements Probe.
func (Real) MemTotalBytes() (uint64, error) { return 0, errUnsupported }

// NumCPU implements Probe.
func (Real) NumCPU() int { return runtime.NumCPU() }

// SocketProbe implements Probe.
func (Real) SocketProbe(int) error { return errUnsupported }

// LookPath implements Probe.
func (Real) LookPath(name string) (string, error) { return exec.LookPath(name) }
