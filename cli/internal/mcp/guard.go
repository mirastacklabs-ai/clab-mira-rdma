// SPDX-License-Identifier: Apache-2.0

// Package mcp holds the MCP tutor server pieces.
package mcp

import (
	"errors"
	"strings"
)

// ErrNotReadOnly is returned for any command outside the read-only allowlist.
var ErrNotReadOnly = errors.New("not a read-only command; use apply (a demonstration) for this")

const resultsDir = "/root/results/"

// ParseReadOnly splits cmd and returns its argv if it is an allowlisted
// read-only command; otherwise it returns ErrNotReadOnly.
func ParseReadOnly(cmd string) ([]string, error) {
	if !safeChars(cmd) {
		return nil, ErrNotReadOnly
	}
	argv := strings.Fields(cmd)
	if len(argv) == 0 {
		return nil, ErrNotReadOnly
	}
	if argv[0] == "cat" {
		if len(argv) == 2 && resultFile(argv[1]) {
			return argv, nil
		}
		return nil, ErrNotReadOnly
	}
	// Globs are only tolerated for cat file names.
	if strings.ContainsAny(cmd, "*?[") || !allowed(argv) {
		return nil, ErrNotReadOnly
	}
	return argv, nil
}

// safeChars rejects shell metacharacters, quotes, control chars (newline,
// tab...) and anything non-ASCII.
func safeChars(s string) bool {
	for _, r := range s {
		if r < ' ' || r > '~' || strings.ContainsRune(";|&$`<>(){}\\'\"", r) {
			return false
		}
	}
	return true
}

func resultFile(p string) bool {
	name, ok := strings.CutPrefix(p, resultsDir)
	return ok && name != "" && !strings.Contains(name, "/") && !strings.Contains(name, "..")
}

func in(s string, set ...string) bool {
	for _, x := range set {
		if s == x {
			return true
		}
	}
	return false
}

func allowed(a []string) bool {
	switch a[0] {
	case "mira-cli":
		return len(a) >= 2 && a[1] == "show"
	case "mira-dev":
		return len(a) == 1
	case "rdma":
		return len(a) >= 3 && in(a[1], "statistic", "link", "dev", "res") && a[2] == "show"
	case "mira-dcb":
		return len(a) >= 3 && a[2] == "show"
	case "ip":
		i := 1
		for i < len(a) && in(a[i], "-s", "-d", "-j", "-4", "-6") {
			i++
		}
		if i >= len(a) || !in(a[i], "link", "addr", "route", "neigh") {
			return false
		}
		return i+1 >= len(a) || in(a[i+1], "show", "list")
	case "ethtool":
		return len(a) == 3 && a[1] == "-S" && !strings.HasPrefix(a[2], "-")
	case "tc":
		return len(a) >= 4 && a[1] == "-s" && in(a[2], "qdisc", "class", "filter") && a[3] == "show"
	case "ibv_devinfo", "ibstat", "ibnetdiscover", "sminfo", "ibroute", "iblinkinfo":
		return true
	}
	return false
}

// ShellJoin single-quotes each argument for sh -c; an embedded quote is
// written as quote, backslash, quote, quote.
func ShellJoin(argv []string) string {
	q := make([]string, len(argv))
	for i, s := range argv {
		q[i] = "'" + strings.ReplaceAll(s, "'", `'\''`) + "'"
	}
	return strings.Join(q, " ")
}
