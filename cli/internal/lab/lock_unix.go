// SPDX-License-Identifier: Apache-2.0

//go:build darwin || linux

package lab

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"syscall"
	"time"
)

// lock takes an exclusive flock on Home/state.lock so concurrent mira commands cannot corrupt the state. It polls,
// so it honours ctx and can tell the user why it is waiting.
func (e *Engine) lock(ctx context.Context) (func(), error) {
	if err := os.MkdirAll(e.Home, 0o755); err != nil {
		return nil, err
	}
	f, err := os.OpenFile(filepath.Join(e.Home, "state.lock"), os.O_CREATE|os.O_RDWR, 0o644)
	if err != nil {
		return nil, err
	}
	told := false
	var deadline <-chan time.Time
	if e.LockWait > 0 {
		t := time.NewTimer(e.LockWait)
		defer t.Stop()
		deadline = t.C
	}
	for {
		err := syscall.Flock(int(f.Fd()), syscall.LOCK_EX|syscall.LOCK_NB)
		if err == nil {
			return func() { _ = f.Close() }, nil // closing releases the lock
		}
		if !errors.Is(err, syscall.EWOULDBLOCK) {
			_ = f.Close()
			return nil, err
		}
		if !told && e.LockWait == 0 {
			fmt.Fprintln(os.Stderr, "waiting for another mira lab command...")
			told = true
		}
		select {
		case <-ctx.Done():
			_ = f.Close()
			return nil, ctx.Err()
		case <-deadline:
			_ = f.Close()
			return nil, ErrBusy
		case <-time.After(200 * time.Millisecond):
		}
	}
}
