// SPDX-License-Identifier: Apache-2.0

package runner

import (
	"reflect"
	"testing"
)

func env(m map[string]string) func(string) string { return func(k string) string { return m[k] } }

func TestResolveContext(t *testing.T) {
	cases := []struct {
		name, flag, goos string
		env              map[string]string
		want             string
	}{
		{"flag wins", "x", "darwin", map[string]string{"MIRA_DOCKER_CONTEXT": "y"}, "x"},
		{"env", "", "darwin", map[string]string{"MIRA_DOCKER_CONTEXT": "y"}, "y"},
		{"darwin arm64", "", "darwin", nil, "colima-mira"},
		{"darwin amd64", "", "darwin", map[string]string{"MIRA_ARCH": "x86_64"}, "colima-mira-amd64"},
		{"darwin env beats arch", "", "darwin", map[string]string{"MIRA_ARCH": "x86_64", "MIRA_DOCKER_CONTEXT": "y"}, "y"},
		{"linux current", "", "linux", map[string]string{"MIRA_ARCH": "x86_64"}, ""},
	}
	for _, c := range cases {
		if got := ResolveContext(c.flag, env(c.env), c.goos); got != c.want {
			t.Errorf("%s: got %q want %q", c.name, got, c.want)
		}
	}
}

func TestHostImage(t *testing.T) {
	const repo = "ghcr.io/mirastacklabs-ai/mira-host:"
	cases := []struct{ version, override, want string }{
		{"v0.1.0-alpha.1", "", repo + "0.1.0-alpha.1"},
		{"v1.2.3", "", repo + "1.2.3"},
		{"1.2.3", "", repo + "1.2.3"},
		{"v1.0.0-rc.1", "", repo + "1.0.0-rc.1"},
		{"1.0.0-rc.1", "", repo + "1.0.0-rc.1"},
		{"dev", "", repo + "edge"},
		{"v0.1.0-3-gabc123", "", repo + "edge"},
		{"abc123", "", repo + "edge"},
		{"v1.2.3", "x/y:dev", "x/y:dev"},
	}
	for _, c := range cases {
		if got := HostImage(c.version, env(map[string]string{"MIRA_HOST_IMAGE": c.override})); got != c.want {
			t.Errorf("%s: got %q want %q", c.version, got, c.want)
		}
	}
}

func TestSwitchImage(t *testing.T) {
	const repo = "ghcr.io/mirastacklabs-ai/mira-switch:"
	cases := []struct{ version, override, want string }{
		{"v0.2.0", "", repo + "0.2.0"},
		{"v0.1.0-alpha.1", "", repo + "0.1.0-alpha.1"},
		{"dev", "", repo + "edge"},
		{"v0.1.0-3-gabc123-dirty", "", repo + "edge"},
		{"v1.2.3", "x/y:dev", "x/y:dev"},
	}
	for _, c := range cases {
		if got := SwitchImage(c.version, env(map[string]string{"MIRA_SWITCH_IMAGE": c.override})); got != c.want {
			t.Errorf("%s: got %q want %q", c.version, got, c.want)
		}
	}
}

func TestIbsimImage(t *testing.T) {
	const repo = "ghcr.io/mirastacklabs-ai/mira-ibsim:"
	cases := []struct{ version, override, want string }{
		{"v0.6.0", "", repo + "0.6.0"},
		{"dev", "", repo + "edge"},
		{"v0.1.0-3-gabc123", "", repo + "edge"},
		{"v1.2.3", "x/y:dev", "x/y:dev"},
	}
	for _, c := range cases {
		if got := IbsimImage(c.version, env(map[string]string{"MIRA_IBSIM_IMAGE": c.override})); got != c.want {
			t.Errorf("%s: got %q want %q", c.version, got, c.want)
		}
	}
}

func TestPortSpeed(t *testing.T) {
	cases := []struct{ name, ctx, override, want string }{
		{"amd64 VM", "colima-mira-amd64", "", "200"},
		{"arm64 VM", "colima-mira", "", "1000"},
		{"current context", "", "", "1000"},
		{"other context", "colima", "", "1000"},
		{"override on amd64", "colima-mira-amd64", "400", "400"},
		{"override on arm64", "colima-mira", "100", "100"},
	}
	for _, c := range cases {
		if got := PortSpeed(c.ctx, env(map[string]string{"MIRA_PORT_SPEED": c.override})); got != c.want {
			t.Errorf("%s: got %q want %q", c.name, got, c.want)
		}
	}
}

func TestTimeScale(t *testing.T) {
	cases := []struct{ name, ctx, override, want string }{
		{"amd64 VM", "colima-mira-amd64", "", timeScaleAmd64},
		{"arm64 VM", "colima-mira", "", timeScaleArm64},
		{"current context", "", "", timeScaleArm64},
		{"override", "colima-mira-amd64", "40", "40"},
	}
	for _, c := range cases {
		if got := TimeScale(c.ctx, env(map[string]string{"MIRA_DCQCN_TIME_SCALE": c.override})); got != c.want {
			t.Errorf("%s: got %q want %q", c.name, got, c.want)
		}
	}
}

func TestStallMs(t *testing.T) {
	cases := []struct{ name, ctx, override, want string }{
		{"amd64 VM", "colima-mira-amd64", "", "185"},
		{"arm64 VM", "colima-mira", "", "0"},
		{"current context", "", "", "0"},
		{"override", "colima-mira-amd64", "100", "100"},
	}
	for _, c := range cases {
		if got := StallMs(c.ctx, env(map[string]string{"MIRA_DCQCN_STALL_MS": c.override})); got != c.want {
			t.Errorf("%s: got %q want %q", c.name, got, c.want)
		}
	}
}

func TestClabImage(t *testing.T) {
	if got := ClabImage(env(nil)); got != "ghcr.io/srl-labs/clab:0.83.0" {
		t.Errorf("default %q", got)
	}
	if got := ClabImage(env(map[string]string{"MIRA_CLAB_IMAGE": "c:1"})); got != "c:1" {
		t.Errorf("override %q", got)
	}
}

func TestArgsAndParse(t *testing.T) {
	d := &Docker{Context: "colima-mira"}
	if got := d.args("ps"); !reflect.DeepEqual(got, []string{"--context", "colima-mira", "ps"}) {
		t.Errorf("args %v", got)
	}
	if got := (&Docker{}).args("ps"); !reflect.DeepEqual(got, []string{"ps"}) {
		t.Errorf("args %v", got)
	}
	cs := parseContainers("clab-a-h1\trunning\nclab-a-h2\texited\n")
	if len(cs) != 2 || cs[1].State != "exited" {
		t.Errorf("containers %v", cs)
	}
	if len(parseContainers("")) != 0 {
		t.Error("empty output should yield no containers")
	}
}
