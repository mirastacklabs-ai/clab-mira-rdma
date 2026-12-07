// SPDX-License-Identifier: Apache-2.0

package runner

import (
	"bytes"
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"math"
	"os/exec"
	"strconv"
	"strings"
	"syscall"
	"time"
)

// Docker implements Exec and Clab by shelling out to the docker CLI.
type Docker struct {
	Context   string // docker context; empty = current
	ClabImage string
	HostImage string // passed to the clab container as MIRA_HOST_IMAGE

	SwitchImage string // passed to the clab container as MIRA_SWITCH_IMAGE
	IbsimImage  string // passed to the clab container as MIRA_IBSIM_IMAGE
	PortSpeed   string // passed to the clab container as MIRA_PORT_SPEED
	StallMs     string // passed to the clab container as MIRA_DCQCN_STALL_MS (ACK stall allowance of the R_min floor, plan D58)
	TimeScale   string // passed to the clab container as MIRA_DCQCN_TIME_SCALE (DCQCN time scale S, plan D49)
}

var (
	_ Exec = (*Docker)(nil)
	_ Clab = (*Docker)(nil)
)

func (d *Docker) args(a ...string) []string {
	if d.Context != "" {
		return append([]string{"--context", d.Context}, a...)
	}
	return a
}

// Run implements Exec. The command runs under `timeout` inside the container so it dies with its deadline.
func (d *Docker) Run(ctx context.Context, container, cmd string, timeout time.Duration) (string, int, error) {
	secs := strconv.Itoa(int(math.Ceil(timeout.Seconds())))
	cctx, cancel := context.WithTimeout(ctx, timeout+5*time.Second) // backstop if the container itself hangs
	defer cancel()
	c := exec.CommandContext(cctx, "docker", d.args("exec", container, "timeout", "-k", "2", secs, "sh", "-c", cmd)...)
	var out, errb bytes.Buffer
	c.Stdout, c.Stderr = &out, &errb
	c.WaitDelay = 2 * time.Second
	err := c.Run()
	var ee *exec.ExitError
	switch {
	case err == nil:
		return out.String(), 0, nil
	case ctx.Err() != nil:
		return out.String(), -1, ctx.Err()
	case errors.Is(cctx.Err(), context.DeadlineExceeded):
		return out.String(), -1, fmt.Errorf("timed out after %s", timeout)
	case errors.As(err, &ee) && (ee.ExitCode() == 124 || ee.ExitCode() == 137):
		return out.String(), -1, fmt.Errorf("timed out after %s", timeout)
	case errors.As(err, &ee) && isDockerError(errb.String()):
		return out.String(), -1, fmt.Errorf("docker exec failed: %s", strings.TrimSpace(errb.String()))
	case errors.As(err, &ee):
		return out.String(), ee.ExitCode(), nil
	default:
		return out.String(), -1, err
	}
}

// isDockerError recognises docker's own exec failures (as opposed to the command's stderr).
func isDockerError(stderr string) bool {
	for _, m := range []string{"No such container", "is not running", "Error response from daemon"} {
		if strings.Contains(stderr, m) {
			return true
		}
	}
	return false
}

// clabRun runs `containerlab args...` in a named clab container with dir mounted at the same path. On timeout or
// cancellation the container is removed, so nothing keeps deploying behind our back.
func (d *Docker) clabRun(ctx context.Context, limit time.Duration, dir, lab string, args ...string) error {
	ctx, cancel := context.WithTimeout(ctx, limit)
	defer cancel()
	cname := "mira-clab-" + lab + "-" + randHex()
	a := []string{"run", "--rm", "--name", cname, "--privileged", "--network", "host", "--pid", "host",
		"-e", "MIRA_HOST_IMAGE=" + d.HostImage,
		"-e", "MIRA_SWITCH_IMAGE=" + d.SwitchImage,
		"-e", "MIRA_IBSIM_IMAGE=" + d.IbsimImage,
		"-e", "MIRA_PORT_SPEED=" + d.PortSpeed,
		"-e", "MIRA_DCQCN_TIME_SCALE=" + d.TimeScale,
		"-e", "MIRA_DCQCN_STALL_MS=" + d.StallMs,
		"-v", "/var/run/docker.sock:/var/run/docker.sock",
		"-v", dir + ":" + dir, "-w", dir, d.ClabImage, "containerlab"}
	c := exec.CommandContext(ctx, "docker", d.args(append(a, args...)...)...)
	c.Cancel = func() error { return c.Process.Signal(syscall.SIGTERM) }
	c.WaitDelay = 5 * time.Second
	out, err := c.CombinedOutput()
	if err == nil {
		return nil
	}
	if ctx.Err() != nil {
		rctx, rcancel := context.WithTimeout(context.WithoutCancel(ctx), 30*time.Second)
		defer rcancel()
		_ = exec.CommandContext(rctx, "docker", d.args("rm", "-f", cname)...).Run()
		err = fmt.Errorf("%w (limit %s)", ctx.Err(), limit)
	}
	return fmt.Errorf("containerlab %s failed: %w\n%s", args[0], err, tail(string(out), 20))
}

func randHex() string {
	b := make([]byte, 4)
	_, _ = rand.Read(b)
	return hex.EncodeToString(b)
}

const (
	deployLimit  = 10 * time.Minute
	destroyLimit = 3 * time.Minute
)

// Deploy implements Clab.
func (d *Docker) Deploy(ctx context.Context, dir, topo, name string) error {
	return d.clabRun(ctx, deployLimit, dir, name, "deploy", "-t", topo, "--reconfigure")
}

// Destroy implements Clab.
func (d *Docker) Destroy(ctx context.Context, dir, topo, name string) error {
	return d.clabRun(ctx, destroyLimit, dir, name, "destroy", "-t", topo, "--cleanup")
}

// Remove force-removes the named containers.
func (d *Docker) Remove(ctx context.Context, names []string) error {
	if len(names) == 0 {
		return nil
	}
	out, err := exec.CommandContext(ctx, "docker", d.args(append([]string{"rm", "-f"}, names...)...)...).CombinedOutput()
	if err != nil {
		return fmt.Errorf("docker rm -f: %w\n%s", err, tail(string(out), 5))
	}
	return nil
}

// Containers implements Clab: containers carrying the label containerlab=<name>.
func (d *Docker) Containers(ctx context.Context, name string) ([]Container, error) {
	c := exec.CommandContext(ctx, "docker", d.args("ps", "-a", "--filter", "label=containerlab="+name,
		"--format", "{{.Names}}\t{{.State}}")...)
	out, err := c.Output()
	if err != nil {
		return nil, fmt.Errorf("docker ps: %w", err)
	}
	return parseContainers(string(out)), nil
}

func parseContainers(s string) []Container {
	var cs []Container
	for _, line := range strings.Split(strings.TrimSpace(s), "\n") {
		if n, st, ok := strings.Cut(line, "\t"); ok {
			cs = append(cs, Container{Name: n, State: st})
		}
	}
	return cs
}

func tail(s string, n int) string {
	lines := strings.Split(strings.TrimSpace(s), "\n")
	if len(lines) > n {
		lines = lines[len(lines)-n:]
	}
	return strings.Join(lines, "\n")
}
