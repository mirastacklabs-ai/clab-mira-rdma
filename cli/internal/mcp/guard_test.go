// SPDX-License-Identifier: Apache-2.0

package mcp

import (
	"reflect"
	"testing"
)

func TestParseReadOnly(t *testing.T) {
	allowed := []string{
		"mira-cli show pfc counters --json",
		"mira-dev",
		"rdma statistic show link rxe0/1",
		"rdma link show",
		"mira-dcb pfc show dev eth1",
		"ip -j -s link show eth1",
		"ip addr",
		"ip -4 route list",
		"ethtool -S eth1",
		"tc -s qdisc show dev eth1",
		"ibv_devinfo -v",
		"ibstat",
		"ibnetdiscover",
		"sminfo",
		"ibroute 1",
		"iblinkinfo",
		"cat /root/results/t2_pfc.json",
	}
	for _, c := range allowed {
		if _, err := ParseReadOnly(c); err != nil {
			t.Errorf("%q: want allowed, got %v", c, err)
		}
	}
	refused := []string{
		"mira-cli config interface pfc enable",
		"mira-cli show x; rm -rf /",
		"rdma statistic show $(mira-dev)",
		"echo `id`",
		"ip link set eth1 down",
		"cat /root/results/../../etc/shadow",
		"cat /etc/passwd",
		"mira-cli show\nreboot",
		"mira-cli show | sh",
		"mira-cli show 'x'",
		"mira-cli show *",
		"mira-dev eth0",
		"ethtool -K eth1 tso off",
		"ethtool -S eth1 eth2",
		"tc qdisc del dev eth1 root",
		"rdma link add rxe0 type rxe netdev eth1",
		"cat /root/results/a/b",
		"cat /root/results/",
		"cat /root/results/a /etc/passwd",
		"ip netns exec x sh",
		"",
		"   ",
	}
	for _, c := range refused {
		if _, err := ParseReadOnly(c); err == nil {
			t.Errorf("%q: want refused", c)
		} else if err.Error() != "not a read-only command; use apply (a demonstration) for this" {
			t.Errorf("%q: wrong error %q", c, err)
		}
	}
	got, _ := ParseReadOnly("  mira-cli   show pfc ")
	if want := []string{"mira-cli", "show", "pfc"}; !reflect.DeepEqual(got, want) {
		t.Errorf("argv = %v, want %v", got, want)
	}
}

func TestShellJoinRoundTrip(t *testing.T) {
	if got := ShellJoin([]string{"mira-cli", "show", "it's"}); got != `'mira-cli' 'show' 'it'\''s'` {
		t.Errorf("got %s", got)
	}
	if got := ShellJoin(nil); got != "" {
		t.Errorf("empty: %q", got)
	}
}
