// SPDX-License-Identifier: Apache-2.0

// Package runner talks to Docker (exec into lab containers) and to containerlab (run as a container).
package runner

import (
	"context"
	"regexp"
	"time"
)

// Exec runs a shell command inside a container.
type Exec interface {
	// Run executes `sh -c cmd` in container. A non-zero exit status is reported in exit, not err;
	// err covers failures to run the command and timeouts.
	Run(ctx context.Context, container, cmd string, timeout time.Duration) (stdout string, exit int, err error)
}

// Container describes one lab node container.
type Container struct {
	Name  string
	State string
}

// Clab deploys and destroys labs.
type Clab interface {
	// Deploy and Destroy rely on the topology file's own `name:`, which the engine sets to name at extraction.
	Deploy(ctx context.Context, dir, topo, name string) error
	Destroy(ctx context.Context, dir, topo, name string) error
	// Containers lists the containers labelled containerlab=<name>.
	Containers(ctx context.Context, name string) ([]Container, error)
	Remove(ctx context.Context, names []string) error
}

// ContainerName is the container name containerlab gives node in lab name.
func ContainerName(lab, node string) string { return "clab-" + lab + "-" + node }

const (
	// DefaultClabImage is the pinned containerlab image.
	DefaultClabImage = "ghcr.io/srl-labs/clab:0.83.0"
	hostImageRepo    = "ghcr.io/mirastacklabs-ai/mira-host"
)

var (
	semver = regexp.MustCompile(`^v(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)$`)
	// describe matches `git describe` output for commits after a tag (v0.1.0-3-gabc123[-dirty]): no such image exists.
	describe = regexp.MustCompile(`-\d+-g[0-9a-f]+(-dirty)?$`)
)

// ResolveContext picks the docker context: flag, MIRA_DOCKER_CONTEXT, then colima-mira[-amd64] on darwin.
// An empty result means "use the current context".
func ResolveContext(flag string, getenv func(string) string, goos string) string {
	if flag != "" {
		return flag
	}
	if v := getenv("MIRA_DOCKER_CONTEXT"); v != "" {
		return v
	}
	if goos == "darwin" {
		if getenv("MIRA_ARCH") == "x86_64" {
			return "colima-mira-amd64"
		}
		return "colima-mira"
	}
	return ""
}

// HostImage returns MIRA_HOST_IMAGE if set, else mira-host tagged with the release version, else :edge.
func HostImage(version string, getenv func(string) string) string {
	if v := getenv("MIRA_HOST_IMAGE"); v != "" {
		return v
	}
	if m := semver.FindStringSubmatch(version); m != nil && !describe.MatchString(version) {
		return hostImageRepo + ":" + m[1]
	}
	return hostImageRepo + ":edge"
}

// ClabImage returns MIRA_CLAB_IMAGE if set, else the pinned default.
func ClabImage(getenv func(string) string) string {
	if v := getenv("MIRA_CLAB_IMAGE"); v != "" {
		return v
	}
	return DefaultClabImage
}
