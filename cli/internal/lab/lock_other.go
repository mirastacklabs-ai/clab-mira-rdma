// SPDX-License-Identifier: Apache-2.0

//go:build !darwin && !linux

package lab

import "context"

// lock is a no-op where flock is unavailable.
func (e *Engine) lock(context.Context) (func(), error) { return func() {}, nil }
