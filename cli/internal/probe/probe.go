// SPDX-License-Identifier: Apache-2.0

// Package probe abstracts everything doctor needs to know about the host so
// checks can be tested against fixtures instead of the real machine.
package probe

import (
	"errors"
	"io/fs"
)

// Errno-like sentinel errors returned by SocketProbe.
var (
	// ErrAddrFamilyUnsupported means the kernel lacks the address family (EAFNOSUPPORT).
	ErrAddrFamilyUnsupported = errors.New("address family not supported")
	// ErrPermission means the probe lacked privilege (EPERM/EACCES).
	ErrPermission = errors.New("permission denied")
)

// AFXDP is the address family number for XDP sockets (AF_XDP).
const AFXDP = 44

// Probe is the system interface used by doctor checks.
type Probe interface {
	// GOOS returns the operating system name (runtime.GOOS semantics).
	GOOS() string
	// FS is the filesystem root; paths are relative (e.g. "proc/kallsyms").
	FS() fs.FS
	// KernelRelease returns the uname release string.
	KernelRelease() (string, error)
	// MemTotalBytes returns total physical memory.
	MemTotalBytes() (uint64, error)
	// NumCPU returns the number of usable CPUs.
	NumCPU() int
	// SocketProbe opens and closes a raw socket of the given family.
	// It returns ErrAddrFamilyUnsupported, ErrPermission, or another error.
	SocketProbe(family int) error
	// LookPath reports whether an executable is on PATH.
	LookPath(name string) (string, error)
}
