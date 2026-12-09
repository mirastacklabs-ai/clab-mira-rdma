// SPDX-License-Identifier: Apache-2.0

// Package mcp holds the MCP tutor server pieces.
package mcp

import (
	"errors"
	"regexp"
	"strings"
)

// ErrNotReadOnly is returned for any command outside the read-only allowlist.
var ErrNotReadOnly = errors.New("show runs read-only commands only: mira-cli show or mira-cli ... --help, rdma/ip/ethtool/tc/mira-dcb show queries, ib* queries, cat of files in /root/results")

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
		if len(argv) >= 2 && allResultFiles(argv[1:]) {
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

func allResultFiles(paths []string) bool {
	for _, p := range paths {
		if !resultFile(p) {
			return false
		}
	}
	return true
}

// helpArgs reports whether a is a CLI path of plain words ending in --help (mira-cli knows no -h: it would be a positional word).
func helpArgs(a []string) bool {
	if len(a) < 1 || a[len(a)-1] != "--help" {
		return false
	}
	for _, w := range a[:len(a)-1] {
		if !wordRe.MatchString(w) {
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
		return len(a) >= 2 && (a[1] == "show" || helpArgs(a[1:]))
	case "mira-dev":
		return len(a) == 1
	case "rdma":
		return len(a) >= 3 && in(a[1], "statistic", "link", "dev", "res") && a[2] == "show"
	case "mira-dcb":
		return len(a) >= 3 && a[2] == "show"
	case "ip":
		i := 1
		for i < len(a) && in(a[i], "-s", "-d", "-j", "-4", "-6", "-br", "-brief", "-o", "-oneline") {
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
	case "ibstat", "ibnetdiscover", "sminfo", "iblinkinfo":
		// Bare only: their options and positional args can write files or
		// change fabric state.
		return len(a) == 1
	case "ibroute":
		return ibrouteArgs(a[1:])
	case "ibv_devinfo":
		return devinfoArgs(a[1:])
	}
	return false
}

var (
	wordRe = regexp.MustCompile(`^[A-Za-z0-9][A-Za-z0-9_.:/-]*$`)
	numRe  = regexp.MustCompile(`^(0[xX][0-9a-fA-F]+|[0-9]+)(,(0[xX][0-9a-fA-F]+|[0-9]+))*$`)
	devRe  = regexp.MustCompile(`^[A-Za-z0-9_.-]+$`)
	portRe = regexp.MustCompile(`^[0-9]+$`)
)

func ibrouteArgs(a []string) bool {
	for _, x := range a {
		if !in(x, "-a", "-n", "-M", "-L", "-G", "-D") && !numRe.MatchString(x) {
			return false
		}
	}
	return true
}

func devinfoArgs(a []string) bool {
	for i := 0; i < len(a); i++ {
		switch {
		case in(a[i], "-v", "-l"):
		case a[i] == "-d" && i+1 < len(a) && devRe.MatchString(a[i+1]) && a[i+1][0] != '-':
			i++
		case a[i] == "-i" && i+1 < len(a) && portRe.MatchString(a[i+1]):
			i++
		default:
			return false
		}
	}
	return true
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
