// SPDX-License-Identifier: Apache-2.0

// Package labs embeds the lab definitions (directories holding a lab.yaml) into the mira binary.
package labs

import "embed"

// FS holds every lab directory whose name starts with "m" (m0-..., m1-..., ...), at the FS root.
// The committed placeholder file mira-labs.keep also matches the pattern: go:embed fails when a
// pattern matches nothing, and the placeholder keeps the package compiling while no lab exists.
// Directories without lab.yaml (and the placeholder) are ignored by labspec.Load.
//
//go:embed all:m*
var FS embed.FS
