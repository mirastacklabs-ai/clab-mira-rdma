// SPDX-License-Identifier: Apache-2.0

package main

import (
	"bytes"
	"errors"
	"io/fs"
	"runtime"
	"strings"
	"testing"
	"testing/fstest"
)

type stubProbe struct{ goos string }

func (s stubProbe) GOOS() string                   { return s.goos }
func (s stubProbe) FS() fs.FS                      { return fstest.MapFS{} }
func (s stubProbe) KernelRelease() (string, error) { return "6.8.0", nil }
func (s stubProbe) MemTotalBytes() (uint64, error) { return 16 << 30, nil }
func (s stubProbe) NumCPU() int                    { return 8 }
func (s stubProbe) SocketProbe(int) error          { return nil }
func (s stubProbe) LookPath(string) (string, error) {
	return "", errors.New("nf")
}

func run(t *testing.T, goos string, args ...string) (string, error) {
	t.Helper()
	var out bytes.Buffer
	root := newRoot(stubProbe{goos}, &out, false)
	root.SetArgs(args)
	err := root.Execute()
	return out.String(), err
}

func TestDoctorExitCodes(t *testing.T) {
	out, err := run(t, "darwin", "doctor")
	var ee exitError
	if !errors.As(err, &ee) || ee.code != 1 {
		t.Errorf("darwin err = %v, want exit 1", err)
	}
	if !strings.Contains(out, "colima ssh -p mira") {
		t.Errorf("missing fix hint:\n%s", out)
	}
	// docker missing -> FAIL on linux too; flag parsing and JSON path.
	out, err = run(t, "linux", "doctor", "--json", "--no-color")
	if !errors.As(err, &ee) || ee.code != 1 || !strings.HasPrefix(out, "{") {
		t.Errorf("linux json err=%v out=%q", err, out)
	}
	if _, err = run(t, "linux", "doctor", "--bogus"); err == nil || errors.As(err, &ee) {
		t.Errorf("bad flag should be a plain error (exit 2), got %v", err)
	}
}

func TestVersion(t *testing.T) {
	out, err := run(t, "linux", "version")
	want := "dev\ncommit: none\ndate: unknown\ngo: " + runtime.Version() + "\n"
	if err != nil || out != want {
		t.Errorf("out=%q err=%v", out, err)
	}
}
