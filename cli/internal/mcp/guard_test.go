// SPDX-License-Identifier: Apache-2.0

package mcp

import (
	"reflect"
	"strings"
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
		"ip -br addr show dev eth1",
		"ip -brief -4 addr show",
		"ip -o -6 route show",
		"ip -oneline link",
		"ethtool -S eth1",
		"tc -s qdisc show dev eth1",
		"ibv_devinfo -v",
		"ibv_devinfo -d rxe0 -i 1",
		"ibroute -a -n 0x1f",
		"ibroute -D 0,1,2",
		"ibstat",
		"ibnetdiscover",
		"sminfo",
		"ibroute 1",
		"iblinkinfo",
		"cat /root/results/t2_pfc.json",
		"cat /root/results/t1_w0.json /root/results/t1_w1.json",
		"mira-cli --help",
		"mira-cli config --help",
		"mira-cli show --help",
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
		"ip -br addr add 10.0.0.9/24 dev eth1",
		"ip -batch x",
		"ip -br -force addr show",
		"ip -br",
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
		"ibnetdiscover /etc/passwd",
		"ibnetdiscover --cache x",
		"sminfo -s 3 1",
		"iblinkinfo --load-cache x",
		"ibstat -d x",
		"ibroute -z /etc/passwd",
		"ibroute --node-name-map /etc/x 4",
		"ibv_devinfo -z x",
		"ibv_devinfo -d -v",
		"cat /root/results/a.json /root/results/b/c",
		"cat /root/results/a.json /etc/passwd",
		"cat",
		"mira-cli config interface pfc enable --help; rm x",
		"mira-cli -h",
		"mira-cli clear counters -h",
		"mira-cli config save -h",
		"mira-cli config interface pfc priority Ethernet0 3 on -h",
		"mira-cli config --help x",
		"mira-cli config --force --help",
		"mira-cli config $(id) --help",
		"mira-cli config interface pfc enable",
		"rdma --help",
		"",
		"   ",
	}
	for _, c := range refused {
		if _, err := ParseReadOnly(c); err == nil {
			t.Errorf("%q: want refused", c)
		} else if err.Error() != ErrNotReadOnly.Error() || strings.Contains(err.Error(), "apply") {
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
