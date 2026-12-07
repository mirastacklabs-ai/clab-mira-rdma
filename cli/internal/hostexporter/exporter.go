// SPDX-License-Identifier: Apache-2.0

package hostexporter

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math"
	"net"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"
)

// cnpPrio is the priority a CNP travels in (mira-rpd sends it in priority 6, P4 spec §5); the agent's CNP
// counters are per host, so they carry this priority as their prio label.
const cnpPrio = "6"

// maxReply bounds what is read from any one source.
const maxReply = 1 << 20

// Config names every external input, so tests can point them at fixtures.
type Config struct {
	Interface   string        // data netdev (default eth1), the dev label of PFC and DCQCN series
	SocketPath  string        // mira-rpd control socket
	DcbPath     string        // mira-dcb binary
	RdmaPath    string        // rdma (iproute2) binary: fallback when sysfs has no hw_counters (rxe on kernel 7.x)
	SysRoot     string        // root of /sys
	RdmaDevFile string        // file naming this port's RDMA device (written by mira-host-init); empty or missing: the device whose netdev is Interface
	Timeout     time.Duration // per-source budget, capped at 1 s
}

// DefaultConfig is the in-container layout.
func DefaultConfig() Config {
	return Config{
		Interface:   "eth1",
		SocketPath:  "/run/mira/rpd.sock",
		DcbPath:     "/usr/local/sbin/mira-dcb",
		RdmaPath:    "rdma",
		SysRoot:     "/sys",
		RdmaDevFile: "/run/mira/rdma-dev",
		Timeout:     time.Second,
	}
}

func (c Config) timeout() time.Duration {
	if c.Timeout <= 0 || c.Timeout > time.Second {
		return time.Second
	}
	return c.Timeout
}

// Handler serves GET /metrics; every other path is 404.
func Handler(c Config) http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("/metrics", func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodGet && r.Method != http.MethodHead {
			http.Error(w, "method not allowed", http.StatusMethodNotAllowed)
			return
		}
		w.Header().Set("Content-Type", "text/plain; version=0.0.4; charset=utf-8")
		_, _ = w.Write(Collect(r.Context(), c))
	})
	mux.HandleFunc("/", func(w http.ResponseWriter, _ *http.Request) { http.NotFound(w, nil) })
	return mux
}

// Collect reads all sources concurrently (only for the duration of the scrape) and renders the text format.
// A failed source only turns its source_up to 0.
func Collect(ctx context.Context, c Config) []byte {
	type src struct {
		name string
		fn   func(context.Context, Config, *registry) error
	}
	srcs := []src{{"dcqcn", collectDCQCN}, {"pfc", collectPFC}, {"rdma", collectRDMA}, {"netdev", collectNetdev}}
	regs := make([]*registry, len(srcs))
	errs := make([]error, len(srcs))
	var wg sync.WaitGroup
	for i, s := range srcs {
		wg.Add(1)
		go func() {
			defer wg.Done()
			sctx, cancel := context.WithTimeout(ctx, c.timeout())
			defer cancel()
			// The source runs in its own goroutine with its own registry, so a read that hangs (sysfs ignores
			// ctx) cannot block the scrape past the budget: on timeout the result is dropped, never shared.
			type res struct {
				reg *registry
				err error
			}
			ch := make(chan res, 1)
			go func() {
				r := newRegistry()
				ch <- res{r, s.fn(sctx, c, r)}
			}()
			select {
			case r := <-ch:
				regs[i], errs[i] = r.reg, r.err
			case <-sctx.Done():
				regs[i], errs[i] = newRegistry(), sctx.Err()
			}
		}()
	}
	wg.Wait()
	out := newRegistry()
	for i, s := range srcs {
		up := "1"
		if errs[i] != nil {
			up = "0"
		} else {
			for n, f := range regs[i].fams {
				out.fams[n] = f
			}
		}
		out.add("mira_host_exporter_source_up", "gauge", "1 if the source was read in this scrape, else 0.", up, "source", s.name)
	}
	return out.render()
}

// finite reports whether v is a usable non-negative number.
func finite(v float64) bool { return !math.IsNaN(v) && !math.IsInf(v, 0) && v >= 0 }

// capWriter keeps at most max bytes and fails the write beyond that, which makes the command fail.
type capWriter struct {
	buf bytes.Buffer
	max int
}

func (w *capWriter) Write(p []byte) (int, error) {
	if w.buf.Len()+len(p) > w.max {
		return 0, errors.New("output exceeds limit")
	}
	return w.buf.Write(p)
}

// runCapped runs a command and returns its stdout, at most maxReply bytes.
func runCapped(ctx context.Context, path string, args ...string) ([]byte, error) {
	cmd := exec.CommandContext(ctx, path, args...) //nolint:gosec // path is configuration
	cmd.WaitDelay = 100 * time.Millisecond
	w := &capWriter{max: maxReply}
	cmd.Stdout = w
	if err := cmd.Run(); err != nil {
		return nil, err
	}
	return w.buf.Bytes(), nil
}

// ---- DCQCN (rpd.sock) ----

type rpdCounters struct {
	CnpSent       uint64 `json:"cnp_sent"`
	CnpSuppressed uint64 `json:"cnp_suppressed"`
	CnpRx         uint64 `json:"cnp_rx"`
	NpCE          uint64 `json:"np_ce"`
	RateCuts      uint64 `json:"rate_cuts"`
	RpSlotsFull   uint64 `json:"rp_slots_full"`
}

type rpdFlows struct {
	Flows []struct {
		Peer   string  `json:"peer"`
		Lqpn   uint64  `json:"lqpn"`
		RcKbps uint64  `json:"rc_kbps"`
		RtKbps uint64  `json:"rt_kbps"`
		Alpha  float64 `json:"alpha"`
	} `json:"flows"`
}

// rpdQuery sends one request line and returns the body after the "OK\n" status line.
func rpdQuery(ctx context.Context, path, req string) ([]byte, error) {
	var d net.Dialer
	conn, err := d.DialContext(ctx, "unix", path)
	if err != nil {
		return nil, err
	}
	defer func() { _ = conn.Close() }()
	if dl, ok := ctx.Deadline(); ok {
		_ = conn.SetDeadline(dl)
	}
	if _, err := conn.Write([]byte(req + "\n")); err != nil {
		return nil, err
	}
	b, err := io.ReadAll(io.LimitReader(conn, maxReply))
	if err != nil && len(b) == 0 {
		return nil, err
	}
	if bytes.HasPrefix(b, []byte("ERR ")) {
		return nil, fmt.Errorf("rpd: %s", strings.TrimSpace(string(b[4:])))
	}
	body, ok := bytes.CutPrefix(b, []byte("OK\n"))
	if !ok {
		return nil, errors.New("rpd: malformed reply")
	}
	return body, nil
}

func collectDCQCN(ctx context.Context, c Config, r *registry) error {
	if _, err := os.Stat(c.SocketPath); err != nil {
		return err
	}
	cb, err := rpdQuery(ctx, c.SocketPath, "show counters json")
	if err != nil {
		return err
	}
	var cnt rpdCounters
	if err := json.Unmarshal(cb, &cnt); err != nil {
		return fmt.Errorf("rpd counters: %w", err)
	}
	fb, err := rpdQuery(ctx, c.SocketPath, "show flows json")
	if err != nil {
		return err
	}
	var fl rpdFlows
	if err := json.Unmarshal(fb, &fl); err != nil {
		return fmt.Errorf("rpd flows: %w", err)
	}
	dev := c.Interface
	u := func(v uint64) string { return strconv.FormatUint(v, 10) }
	r.add("mira_host_cnp_sent_total", "counter", "CNPs sent by the notification point.", u(cnt.CnpSent), "dev", dev, "prio", cnpPrio)
	r.add("mira_host_cnp_rx_total", "counter", "CNPs received by the reaction point.", u(cnt.CnpRx), "dev", dev, "prio", cnpPrio)
	r.add("mira_host_cnp_suppressed_total", "counter", "CNPs suppressed by the NP interval filter.", u(cnt.CnpSuppressed), "dev", dev, "prio", cnpPrio)
	r.add("mira_host_np_ce_total", "counter", "CE-marked packets seen by the notification point.", u(cnt.NpCE), "dev", dev)
	r.add("mira_host_rp_rate_cuts_total", "counter", "Rate cuts applied by the reaction point.", u(cnt.RateCuts), "dev", dev)
	r.add("mira_host_rp_slots_full_total", "counter", "Flows not rate-limited because all RP slots were in use.", u(cnt.RpSlotsFull), "dev", dev)
	f := func(v float64) string { return strconv.FormatFloat(v, 'g', -1, 64) }
	for _, fw := range fl.Flows {
		if !finite(fw.Alpha) {
			continue
		}
		l := []string{"dev", dev, "peer", fw.Peer, "qpn", u(fw.Lqpn)}
		r.add("mira_host_rp_rate_bps", "gauge", "Current DCQCN rate of a flow in bit/s.", u(fw.RcKbps*1000), l...)
		r.add("mira_host_rp_target_bps", "gauge", "Current DCQCN target rate of a flow in bit/s.", u(fw.RtKbps*1000), l...)
		r.add("mira_host_rp_alpha", "gauge", "DCQCN congestion estimate alpha of a flow, 0 to 1.", f(fw.Alpha), l...)
	}
	return nil
}

// ---- PFC (mira-dcb) ----

type dcbPFC struct {
	PFC struct {
		PrioPFC     map[string]string `json:"prio-pfc"`
		Requests    map[string]uint64 `json:"requests"`
		Indications map[string]uint64 `json:"indications"`
		Drops       map[string]uint64 `json:"drops"`
	} `json:"pfc"`
}

func collectPFC(ctx context.Context, c Config, r *registry) error {
	out, err := runCapped(ctx, c.DcbPath, "-j", "pfc", "show", "dev", c.Interface)
	if err != nil {
		return fmt.Errorf("mira-dcb: %w", err)
	}
	var d dcbPFC
	if err := json.Unmarshal(out, &d); err != nil {
		return fmt.Errorf("mira-dcb json: %w", err)
	}
	if d.PFC.PrioPFC == nil {
		return errors.New("mira-dcb json: no prio-pfc")
	}
	for p, st := range d.PFC.PrioPFC {
		en := "0"
		if st == "on" {
			en = "1"
		}
		r.add("mira_host_pfc_enabled", "gauge", "1 if PFC is enabled on the priority.", en, "dev", c.Interface, "priority", p)
	}
	emit := func(name, help string, m map[string]uint64) {
		for p, v := range m {
			r.add(name, "counter", help, strconv.FormatUint(v, 10), "dev", c.Interface, "priority", p)
		}
	}
	emit("mira_host_pfc_tx_total", "PFC pause requests sent, per priority.", d.PFC.Requests)
	emit("mira_host_pfc_rx_total", "PFC pause indications received, per priority.", d.PFC.Indications)
	emit("mira_host_pfc_drops_total", "Packets dropped by the PFC agent, per priority.", d.PFC.Drops)
	return nil
}

// ---- RDMA hw_counters ----

func rdmaDevices(c Config) []string {
	if b, err := os.ReadFile(c.RdmaDevFile); err == nil {
		if n := strings.TrimSpace(string(b)); n != "" && !strings.ContainsAny(n, "/\x00") {
			return []string{n}
		}
	}
	// Devices are visible in every netns: take only the one bound to this port's netdev, never all of them.
	m, _ := filepath.Glob(filepath.Join(c.SysRoot, "class/infiniband/*"))
	var own []string
	for _, p := range m {
		b, err := os.ReadFile(filepath.Join(p, "ports/1/gid_attrs/ndevs/0"))
		if err == nil && strings.TrimSpace(string(b)) == c.Interface {
			own = append(own, filepath.Base(p))
		}
	}
	sort.Strings(own)
	return own
}

func collectRDMA(ctx context.Context, c Config, r *registry) error {
	devs := rdmaDevices(c)
	read := 0
	add := func(dev, name, v string) {
		r.add("mira_host_rdma_counter_total", "counter", "RDMA device counters, named as the kernel gives them.", v, "counter", name, "dev", dev)
		read++
	}
	for _, dev := range devs {
		dir := filepath.Join(c.SysRoot, "class/infiniband", dev, "ports/1/hw_counters")
		ents, err := os.ReadDir(dir)
		if err != nil {
			// rxe on recent kernels has no sysfs hw_counters; the same counters come over netlink.
			if m, err := rdmaStat(ctx, c, dev); err == nil {
				for k, v := range m {
					add(dev, k, v)
				}
			}
			continue
		}
		for _, e := range ents {
			if ctx.Err() != nil {
				return ctx.Err()
			}
			if v, ok := readUint(filepath.Join(dir, e.Name())); ok {
				add(dev, e.Name(), v)
			}
		}
	}
	if read == 0 {
		return errors.New("no RDMA counters readable")
	}
	return nil
}

// rdmaStat runs `rdma -j statistic show link <dev>/1` and returns its numeric fields.
func rdmaStat(ctx context.Context, c Config, dev string) (map[string]string, error) {
	out, err := runCapped(ctx, c.RdmaPath, "-j", "statistic", "show", "link", dev+"/1")
	if err != nil {
		return nil, err
	}
	var rows []map[string]any
	if err := json.Unmarshal(out, &rows); err != nil || len(rows) == 0 {
		return nil, errors.New("rdma stat: bad json")
	}
	m := map[string]string{}
	for k, v := range rows[0] {
		if f, ok := v.(float64); ok && k != "port" && finite(f) && f < 1<<63 {
			m[k] = strconv.FormatUint(uint64(f), 10)
		}
	}
	return m, nil
}

// ---- netdev ----

func readUint(path string) (string, bool) {
	b, err := os.ReadFile(path)
	if err != nil {
		return "", false
	}
	s := strings.TrimSpace(string(b))
	if _, err := strconv.ParseUint(s, 10, 64); err != nil {
		return "", false
	}
	return s, true
}

func collectNetdev(_ context.Context, c Config, r *registry) error {
	dir := filepath.Join(c.SysRoot, "class/net", c.Interface, "statistics")
	for _, d := range []string{"rx", "tx"} {
		for _, k := range []string{"bytes", "packets"} {
			if _, ok := readUint(filepath.Join(dir, d+"_"+k)); !ok {
				return fmt.Errorf("netdev %s: %s_%s unreadable", c.Interface, d, k)
			}
		}
	}
	for _, d := range []string{"rx", "tx"} {
		for _, k := range []string{"bytes", "packets"} {
			v, _ := readUint(filepath.Join(dir, d+"_"+k))
			r.add("mira_host_if_"+d+"_"+k+"_total", "counter", "Interface "+d+" "+k+".", v, "if", c.Interface)
		}
	}
	return nil
}
