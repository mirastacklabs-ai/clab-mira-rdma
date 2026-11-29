// SPDX-License-Identifier: Apache-2.0

//go:build linux

package probe

import (
	"errors"
	"io/fs"
	"os"
	"os/exec"
	"runtime"

	"golang.org/x/sys/unix"
)

// Real probes the live Linux host.
type Real struct{}

// New returns the real host probe.
func New() Probe { return Real{} }

// GOOS implements Probe.
func (Real) GOOS() string { return runtime.GOOS }

// FS implements Probe, rooted at "/".
func (Real) FS() fs.FS { return os.DirFS("/") }

// KernelRelease implements Probe.
func (Real) KernelRelease() (string, error) {
	var u unix.Utsname
	if err := unix.Uname(&u); err != nil {
		return "", err
	}
	return unix.ByteSliceToString(u.Release[:]), nil
}

// MemTotalBytes implements Probe.
func (Real) MemTotalBytes() (uint64, error) {
	var si unix.Sysinfo_t
	if err := unix.Sysinfo(&si); err != nil {
		return 0, err
	}
	return uint64(si.Totalram) * uint64(si.Unit), nil
}

// NumCPU implements Probe.
func (Real) NumCPU() int { return runtime.NumCPU() }

// SocketProbe implements Probe.
func (Real) SocketProbe(family int) error {
	fd, err := unix.Socket(family, unix.SOCK_RAW, 0)
	switch {
	case err == nil:
		return unix.Close(fd)
	case errors.Is(err, unix.EAFNOSUPPORT):
		return ErrAddrFamilyUnsupported
	case errors.Is(err, unix.EPERM), errors.Is(err, unix.EACCES):
		return ErrPermission
	default:
		return err
	}
}

// LookPath implements Probe.
func (Real) LookPath(name string) (string, error) { return exec.LookPath(name) }
