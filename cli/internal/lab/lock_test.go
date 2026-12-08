// SPDX-License-Identifier: Apache-2.0

//go:build darwin || linux

package lab

import (
	"context"
	"errors"
	"testing"
	"time"
)

func TestLockWaitReturnsErrBusy(t *testing.T) {
	h := newHarness(t)
	unlock, err := h.e.lock(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	e2 := *h.e
	e2.LockWait = 50 * time.Millisecond
	start := time.Now()
	_, err = e2.lock(context.Background())
	if !errors.Is(err, ErrBusy) {
		t.Fatalf("want ErrBusy, got %v", err)
	}
	if time.Since(start) > 5*time.Second {
		t.Fatal("waited far too long")
	}
	unlock()
	u2, err := e2.lock(context.Background())
	if err != nil {
		t.Fatalf("lock after release: %v", err)
	}
	u2()
}
