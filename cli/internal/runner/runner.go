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
	switchImageRepo  = "ghcr.io/mirastacklabs-ai/mira-switch"
	ibsimImageRepo   = "ghcr.io/mirastacklabs-ai/mira-ibsim"
)

var (
	semver = regexp.MustCompile(`^v?(\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)$`)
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

// imageRef returns env var key if set, else repo tagged with the release version, else :edge.
func imageRef(key, repo, version string, getenv func(string) string) string {
	if v := getenv(key); v != "" {
		return v
	}
	if m := semver.FindStringSubmatch(version); m != nil && !describe.MatchString(version) {
		return repo + ":" + m[1]
	}
	return repo + ":edge"
}

// HostImage returns MIRA_HOST_IMAGE if set, else mira-host tagged with the release version, else :edge.
func HostImage(version string, getenv func(string) string) string {
	return imageRef("MIRA_HOST_IMAGE", hostImageRepo, version, getenv)
}

// SwitchImage returns MIRA_SWITCH_IMAGE if set, else mira-switch tagged with the release version, else :edge.
func SwitchImage(version string, getenv func(string) string) string {
	return imageRef("MIRA_SWITCH_IMAGE", switchImageRepo, version, getenv)
}

// IbsimImage returns MIRA_IBSIM_IMAGE if set, else mira-ibsim tagged with the release version, else :edge.
func IbsimImage(version string, getenv func(string) string) string {
	return imageRef("MIRA_IBSIM_IMAGE", ibsimImageRepo, version, getenv)
}

// PortSpeed returns the simulated switch port speed in Mb/s (plan D26): MIRA_PORT_SPEED if set, else 200 on the
// x86_64 lab VM (QEMU, colima-mira-amd64), else 1000.
func PortSpeed(dockerContext string, getenv func(string) string) string {
	if v := getenv("MIRA_PORT_SPEED"); v != "" {
		return v
	}
	if dockerContext == "colima-mira-amd64" {
		return "200"
	}
	return "1000"
}

// DCQCN time scale S per lab VM (plan D49): sim base RTT / 8 us reference RTT, measured in
// docs/findings/p4-calibration.md. arm64 (1000 Mb/s ports) = 4, amd64 (200 Mb/s ports) = 32.
// Override with MIRA_DCQCN_TIME_SCALE.
const (
	timeScaleArm64 = "4"
	timeScaleAmd64 = "32"
)

// TimeScale returns the DCQCN time scale S (plan D49): MIRA_DCQCN_TIME_SCALE if set, else the per-arch constant
// (x86_64 lab VM = colima-mira-amd64, else arm64 / current context).
func TimeScale(dockerContext string, getenv func(string) string) string {
	if v := getenv("MIRA_DCQCN_TIME_SCALE"); v != "" {
		return v
	}
	if dockerContext == "colima-mira-amd64" {
		return timeScaleAmd64
	}
	return timeScaleArm64
}

// ACK stall allowance for the DCQCN R_min floor (plan D58), in ms. amd64 (QEMU TCG) lab VM: the RC ACK of a paced flow
// was measured up to 185 ms late (D39 measurement, docs/findings/p4-dcqcn-tuning.md); arm64 runs natively: 0.
// Modelled, not real hardware behaviour. Override with MIRA_DCQCN_STALL_MS.
const (
	stallMsArm64 = "0"
	stallMsAmd64 = "185"
)

// StallMs returns the ACK stall allowance in ms (plan D58): MIRA_DCQCN_STALL_MS if set, else per context.
func StallMs(dockerContext string, getenv func(string) string) string {
	if v := getenv("MIRA_DCQCN_STALL_MS"); v != "" {
		return v
	}
	if dockerContext == "colima-mira-amd64" {
		return stallMsAmd64
	}
	return stallMsArm64
}

// ClabImage returns MIRA_CLAB_IMAGE if set, else the pinned default.
func ClabImage(getenv func(string) string) string {
	if v := getenv("MIRA_CLAB_IMAGE"); v != "" {
		return v
	}
	return DefaultClabImage
}
