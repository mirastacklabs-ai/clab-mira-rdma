// SPDX-License-Identifier: Apache-2.0

package hostexporter

import (
	"context"
	"flag"
	"net"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

var update = flag.Bool("update", false, "rewrite golden files")

func readFixture(t *testing.T, name string) []byte {
	t.Helper()
	b, err := os.ReadFile(filepath.Join("testdata", name))
	if err != nil {
		t.Fatal(err)
	}
	return b
}

// fakeRpd serves replies keyed by request line on a unix socket in a temp dir.
func fakeRpd(t *testing.T, replies map[string]string) string {
	t.Helper()
	p := filepath.Join(t.TempDir(), "rpd.sock")
	l, err := net.Listen("unix", p)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = l.Close() })
	go func() {
		for {
			c, err := l.Accept()
			if err != nil {
				return
			}
			buf := make([]byte, 256)
			n, _ := c.Read(buf)
			_, _ = c.Write([]byte(replies[strings.TrimSpace(string(buf[:n]))]))
			_ = c.Close()
		}
	}()
	return p
}

func fakeDcb(t *testing.T, body string) string {
	t.Helper()
	p := filepath.Join(t.TempDir(), "mira-dcb")
	if err := os.WriteFile(p, []byte("#!/bin/sh\n"+body+"\n"), 0o755); err != nil { //nolint:gosec // test script
		t.Fatal(err)
	}
	return p
}

func goodConfig(t *testing.T) Config {
	t.Helper()
	return Config{
		Interface: "eth1",
		SocketPath: fakeRpd(t, map[string]string{
			"show counters json": "OK\n" + string(readFixture(t, "rpd-counters.json")),
			"show flows json":    "OK\n" + string(readFixture(t, "rpd-flows.json")),
		}),
		DcbPath:     fakeDcb(t, "cat testdata/dcb-pfc.json"),
		SysRoot:     "testdata/sys",
		RdmaDevFile: "testdata/rdma-dev",
		Timeout:     time.Second,
	}
}

func TestGolden(t *testing.T) {
	got := Collect(context.Background(), goodConfig(t))
	golden := filepath.Join("testdata", "golden.txt")
	if *update {
		if err := os.WriteFile(golden, got, 0o644); err != nil { //nolint:gosec // test fixture
			t.Fatal(err)
		}
	}
	if want := readFixture(t, "golden.txt"); string(got) != string(want) {
		t.Fatalf("output differs from golden.txt (go test -run Golden -update):\n%s", got)
	}
}

func TestSourceFailures(t *testing.T) {
	cases := []struct {
		name   string
		mutate func(*Config)
		down   string
	}{
		{"no socket", func(c *Config) { c.SocketPath = filepath.Join(t.TempDir(), "none") }, "dcqcn"},
		{"rpd ERR", func(c *Config) { c.SocketPath = fakeRpd(t, map[string]string{"show counters json": "ERR boom\n"}) }, "dcqcn"},
		{"rpd bad json", func(c *Config) {
			c.SocketPath = fakeRpd(t, map[string]string{"show counters json": "OK\n{nope", "show flows json": "OK\n{}"})
		}, "dcqcn"},
		{"rpd no OK", func(c *Config) { c.SocketPath = fakeRpd(t, map[string]string{"show counters json": "hello"}) }, "dcqcn"},
		{"dcb missing", func(c *Config) { c.DcbPath = "/nonexistent/mira-dcb" }, "pfc"},
		{"dcb exit 1", func(c *Config) { c.DcbPath = fakeDcb(t, "exit 1") }, "pfc"},
		{"dcb bad json", func(c *Config) { c.DcbPath = fakeDcb(t, "echo '{'") }, "pfc"},
		{"dcb wrong shape", func(c *Config) { c.DcbPath = fakeDcb(t, "echo '{}'") }, "pfc"},
		{"no sysfs", func(c *Config) { c.SysRoot = t.TempDir() }, "rdma"},
		{"no netdev", func(c *Config) { c.Interface = "eth9" }, "netdev"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			c := goodConfig(t)
			tc.mutate(&c)
			out := string(Collect(context.Background(), c))
			if !strings.Contains(out, `mira_host_exporter_source_up{source="`+tc.down+`"} 0`) {
				t.Errorf("%s not reported down:\n%s", tc.down, out)
			}
			for _, s := range []string{"dcqcn", "pfc", "rdma", "netdev"} {
				if s == tc.down || (tc.name == "no sysfs" && s == "netdev") {
					continue
				}
				if !strings.Contains(out, `source_up{source="`+s+`"} 1`) {
					t.Errorf("source %s should be up:\n%s", s, out)
				}
			}
		})
	}
}

func TestHangingDcbTimesOut(t *testing.T) {
	c := goodConfig(t)
	c.DcbPath = fakeDcb(t, "sleep 5")
	c.Timeout = 200 * time.Millisecond
	start := time.Now()
	out := string(Collect(context.Background(), c))
	if time.Since(start) > 2*time.Second {
		t.Fatal("scrape not bounded by the source timeout")
	}
	if !strings.Contains(out, `source_up{source="pfc"} 0`) {
		t.Errorf("hanging dcb not down:\n%s", out)
	}
}

func TestRdmaDevicesFallbackOwnNetdev(t *testing.T) {
	c := goodConfig(t)
	c.RdmaDevFile = filepath.Join(t.TempDir(), "absent")
	out := string(Collect(context.Background(), c))
	if strings.Contains(out, `dev="rxe-other"`) || !strings.Contains(out, `dev="rxe-lab-h1-abc123"`) {
		t.Errorf("expected only the device bound to eth1:\n%s", out)
	}
	c.Interface = "eth9"
	if out := string(Collect(context.Background(), c)); !strings.Contains(out, `source_up{source="rdma"} 0`) {
		t.Errorf("no matching device must be source_up 0:\n%s", out)
	}
}

func TestOutputCapped(t *testing.T) {
	if _, err := runCapped(context.Background(), "/bin/sh", "-c", "head -c 3000000 /dev/zero"); err == nil {
		t.Error("oversized output accepted")
	}
}

func TestEscapeLabel(t *testing.T) {
	if got := escapeLabel("a\\b\"c\nd"); got != `a\\b\"c\nd` {
		t.Errorf("got %q", got)
	}
}

func TestHandler(t *testing.T) {
	h := Handler(goodConfig(t))
	for path, code := range map[string]int{"/metrics": 200, "/": 404, "/foo": 404} {
		rec := httptest.NewRecorder()
		h.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, path, nil))
		if rec.Code != code {
			t.Errorf("%s: %d, want %d", path, rec.Code, code)
		}
	}
	rec := httptest.NewRecorder()
	h.ServeHTTP(rec, httptest.NewRequest(http.MethodPost, "/metrics", nil))
	if rec.Code != http.StatusMethodNotAllowed {
		t.Errorf("POST: %d", rec.Code)
	}
}

func TestRdmaNetlinkFallback(t *testing.T) {
	c := goodConfig(t)
	c.SysRoot = "testdata/sys-norxe"
	c.RdmaDevFile = filepath.Join(t.TempDir(), "absent")
	c.RdmaPath = fakeDcb(t, "cat testdata/rdma-stat.json")
	out := string(Collect(context.Background(), c))
	for _, want := range []string{
		`mira_host_rdma_counter_total{counter="sent_pkts",dev="rxe-nl"} 10`,
		`mira_host_rdma_counter_total{counter="link_downed",dev="rxe-nl"} 0`,
		`source_up{source="rdma"} 1`,
	} {
		if !strings.Contains(out, want) {
			t.Errorf("missing %q:\n%s", want, out)
		}
	}
	if strings.Contains(out, `"port"`) {
		t.Error("port leaked as a counter")
	}
	c.RdmaPath = fakeDcb(t, "exit 1")
	if out := string(Collect(context.Background(), c)); !strings.Contains(out, `source_up{source="rdma"} 0`) {
		t.Errorf("failing rdma not down:\n%s", out)
	}
}
