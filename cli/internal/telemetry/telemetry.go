// SPDX-License-Identifier: Apache-2.0

// Package telemetry injects the observability nodes of plan P5 (VictoriaMetrics and Grafana) into an extracted lab
// topology, together with the scrape config and the Grafana provisioning tree. It only ever edits the extracted copy
// under $MIRA_HOME, never the lab sources, and `mira lab verify` never calls it (D66).
package telemetry

import (
	"bytes"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path"
	"path/filepath"
	"sort"
	"strconv"
	"strings"

	"gopkg.in/yaml.v3"
)

const (
	// SwitchPort and HostPort are the exporter ports of mira-swd and mira-host-exporter.
	SwitchPort = 9101
	HostPort   = 9102
	vmPort     = 8428

	// ScrapeInterval is the scrape interval of VictoriaMetrics (D68).
	ScrapeInterval = "2s"

	vmNode      = "vm"
	grafanaNode = "grafana"

	// Directory layout below <lab dir>/telemetry, and the container-side mount points.
	rootDir       = "telemetry"
	scrapeFile    = "scrape.yml"
	provisionDir  = "grafana/provisioning"
	dashboardsDir = "grafana/dashboards"
	dashMount     = "/var/lib/mira/dashboards"
)

// Generator produces extra dashboard files (name -> JSON, for example the generated Topology dashboard of T5)
// from the final extracted topology file.
type Generator func(topology []byte) (map[string][]byte, error)

// Options describes one injection.
type Options struct {
	Dir        string // extracted lab directory
	Topology   string // topology file name inside Dir
	Lab        string // containerlab name (container names are clab-<Lab>-<node>)
	Context    string // docker context; selects the Grafana port
	Getenv     func(string) string
	Dashboards fs.FS     // fixed dashboard JSON files (*.json, at the FS root or below); may be nil
	Generate   Generator // may be nil
	PortSpeed  string    // simulated port speed in Mb/s; when set, the written dashboards use it instead of 1000
}

// Result tells the caller where Grafana will answer.
type Result struct {
	Port     int
	URL      string   // http://127.0.0.1:<port>
	Warnings []string // non-fatal findings, for example "no scrape targets found"
}

// Port returns the host port Grafana is published on: per docker context so both lab VMs can run a lab at once
// (D69); MIRA_GRAFANA_PORT overrides it.
func Port(dockerContext string, getenv func(string) string) (int, error) {
	if getenv != nil {
		if v := getenv("MIRA_GRAFANA_PORT"); v != "" {
			p, err := strconv.Atoi(v)
			if err != nil || p < 1 || p > 65535 {
				return 0, fmt.Errorf("MIRA_GRAFANA_PORT %q is not a valid port", v)
			}
			return p, nil
		}
	}
	switch dockerContext {
	case "colima-mira":
		return 13000, nil
	case "colima-mira-amd64":
		return 13001, nil
	}
	return 13002, nil
}

func containerName(lab, node string) string { return "clab-" + lab + "-" + node }

// Inject appends the vm and grafana nodes to the topology file and writes the telemetry files next to it.
func Inject(o Options) (Result, error) {
	port, err := Port(o.Context, o.Getenv)
	if err != nil {
		return Result{}, err
	}
	topoPath := filepath.Join(o.Dir, o.Topology)
	data, err := os.ReadFile(topoPath)
	if err != nil {
		return Result{}, err
	}
	out, targets, err := AppendNodes(data, port)
	if err != nil {
		return Result{}, fmt.Errorf("%s: %w", o.Topology, err)
	}
	var warnings []string
	if len(targets) == 0 {
		warnings = append(warnings, "no mira-switch or mira-host nodes found in the topology; nothing will be scraped")
	}
	files := map[string][]byte{
		path.Join(rootDir, scrapeFile):                                 ScrapeConfig(o.Lab, targets),
		path.Join(rootDir, provisionDir, "datasources", "mira-vm.yml"): Datasource(o.Lab),
		path.Join(rootDir, provisionDir, "dashboards", "mira.yml"):     DashboardProvider(),
		// Grafana logs benign errors when these provisioning directories are missing.
		path.Join(rootDir, provisionDir, "plugins", ".keep"):  nil,
		path.Join(rootDir, provisionDir, "alerting", ".keep"): nil,
	}
	if o.Dashboards != nil {
		err := fs.WalkDir(o.Dashboards, ".", func(p string, d fs.DirEntry, err error) error {
			if err != nil || d.IsDir() || !strings.HasSuffix(p, ".json") {
				return err
			}
			b, err := fs.ReadFile(o.Dashboards, p)
			if err != nil {
				return err
			}
			files[path.Join(rootDir, dashboardsDir, path.Base(p))] = WithPortSpeed(b, o.PortSpeed)
			return nil
		})
		if err != nil {
			return Result{}, fmt.Errorf("dashboards: %w", err)
		}
	}
	if o.Generate != nil {
		extra, err := o.Generate(out)
		if err != nil {
			return Result{}, fmt.Errorf("generate dashboards: %w", err)
		}
		for name, b := range extra {
			if name != path.Base(name) || !strings.HasSuffix(name, ".json") {
				return Result{}, fmt.Errorf("generated dashboard %q must be a plain *.json file name", name)
			}
			files[path.Join(rootDir, dashboardsDir, name)] = b
		}
	}
	// Grafana runs as uid 472 and the VM daemon as another user: everything is world-readable, set explicitly
	// because MkdirAll and WriteFile are subject to the umask (and WriteFile keeps the mode of an existing file).
	if err := mkdirAllPerm(filepath.Join(o.Dir, rootDir, dashboardsDir), o.Dir); err != nil {
		return Result{}, err
	}
	for rel, b := range files {
		p := filepath.Join(o.Dir, filepath.FromSlash(rel))
		if err := mkdirAllPerm(filepath.Dir(p), o.Dir); err != nil {
			return Result{}, err
		}
		if err := writeFilePerm(p, b); err != nil {
			return Result{}, err
		}
	}
	if err := writeFilePerm(topoPath, out); err != nil {
		return Result{}, err
	}
	return Result{Port: port, URL: "http://127.0.0.1:" + strconv.Itoa(port), Warnings: warnings}, nil
}

// mkdirAllPerm creates dir (below base) and chmods every directory from base down to it to 0755.
func mkdirAllPerm(dir, base string) error {
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	for d := dir; d != base && len(d) > len(base); d = filepath.Dir(d) {
		if err := os.Chmod(d, 0o755); err != nil {
			return err
		}
	}
	return nil
}

func writeFilePerm(p string, b []byte) error {
	if err := os.WriteFile(p, b, 0o644); err != nil {
		return err
	}
	return os.Chmod(p, 0o644)
}

// Target is one scrape target: a topology node and its exporter port.
type Target struct {
	Node string
	Port int
}

// AppendNodes returns the topology with the vm and grafana nodes appended to topology.nodes, and the scrape
// targets found in it. Bind sources are relative to the topology file (containerlab resolves them).
func AppendNodes(topo []byte, grafanaPort int) ([]byte, []Target, error) {
	var doc yaml.Node
	if err := yaml.Unmarshal(topo, &doc); err != nil {
		return nil, nil, err
	}
	if len(doc.Content) == 0 {
		return nil, nil, errors.New("empty topology")
	}
	top := mapGet(doc.Content[0], "topology")
	nodes := mapGet(top, "nodes")
	if nodes == nil || nodes.Kind != yaml.MappingNode {
		return nil, nil, errors.New("topology has no topology.nodes map")
	}
	// runner.ContainerName and the scrape config assume containerlab's default "clab-<lab>-<node>" names.
	if v := mapGet(doc.Content[0], "prefix"); v != nil && v.Value != "clab" {
		return nil, nil, fmt.Errorf("top-level prefix %q is not supported: mira expects container names clab-<lab>-<node>; remove the prefix key", v.Value)
	}
	defaults, kinds, groups := mapGet(top, "defaults"), mapGet(top, "kinds"), mapGet(top, "groups")
	var targets []Target
	for i := 0; i+1 < len(nodes.Content); i += 2 {
		name := nodes.Content[i].Value
		if name == vmNode || name == grafanaNode {
			return nil, nil, fmt.Errorf("topology already has a node named %q", name)
		}
		image := resolveImage(nodes.Content[i+1], defaults, kinds, groups)
		switch {
		case strings.Contains(image, "mira-switch"):
			targets = append(targets, Target{name, SwitchPort})
		case strings.Contains(image, "mira-host"):
			targets = append(targets, Target{name, HostPort})
		}
	}
	nodes.Content = append(nodes.Content,
		scalar(vmNode), mustNode(map[string]any{
			"image": VMImage,
			"cmd":   "-promscrape.config=/etc/mira/scrape.yml -retentionPeriod=1d -search.latencyOffset=1s -httpListenAddr=:" + strconv.Itoa(vmPort),
			"binds": []string{"./" + rootDir + "/" + scrapeFile + ":/etc/mira/" + scrapeFile + ":ro"},
		}, "image", "cmd", "binds"),
		scalar(grafanaNode), mustNode(map[string]any{
			"image": GrafanaImage,
			"env": map[string]string{
				"GF_AUTH_ANONYMOUS_ENABLED":          "true",
				"GF_USERS_DEFAULT_THEME":             "light", // match the MiraStack-branded panel the dashboards open from
				"GF_DASHBOARDS_MIN_REFRESH_INTERVAL": "2s",
				"GF_AUTH_ANONYMOUS_ORG_ROLE":         "Viewer",
				"GF_AUTH_BASIC_ENABLED":              "false",
				"GF_AUTH_DISABLE_LOGIN_FORM":         "true",
				"GF_SECURITY_ALLOW_EMBEDDING":        "true",
				"GF_ANALYTICS_REPORTING_ENABLED":     "false",
				"GF_ANALYTICS_CHECK_FOR_UPDATES":     "false",
				"GF_PLUGINS_PREINSTALL_DISABLED":     "true", // offline labs: do not fetch plugins at start
			},
			"binds": []string{
				"./" + rootDir + "/" + provisionDir + ":/etc/grafana/provisioning:ro",
				"./" + rootDir + "/" + dashboardsDir + ":" + dashMount + ":ro",
			},
			"ports": []string{"127.0.0.1:" + strconv.Itoa(grafanaPort) + ":3000"},
		}, "image", "env", "binds", "ports"),
	)
	var buf bytes.Buffer
	enc := yaml.NewEncoder(&buf)
	enc.SetIndent(2)
	if err := enc.Encode(&doc); err != nil {
		return nil, nil, err
	}
	if err := enc.Close(); err != nil {
		return nil, nil, err
	}
	return buf.Bytes(), targets, nil
}

// resolveImage resolves a node's image the containerlab way: node, then its group, then its kind (the kind itself
// taken from node, group, defaults in that order), then topology.defaults.
func resolveImage(node, defaults, kinds, groups *yaml.Node) string {
	var group *yaml.Node
	if g := mapGet(node, "group"); g != nil {
		group = mapGet(groups, g.Value)
	}
	get := func(key string) string {
		for _, n := range []*yaml.Node{node, group} {
			if v := mapGet(n, key); v != nil {
				return v.Value
			}
		}
		return ""
	}
	if img := get("image"); img != "" {
		return img
	}
	kind := get("kind")
	if kind == "" {
		if v := mapGet(defaults, "kind"); v != nil {
			kind = v.Value
		}
	}
	if v := mapGet(mapGet(kinds, kind), "image"); kind != "" && v != nil {
		return v.Value
	}
	if v := mapGet(defaults, "image"); v != nil {
		return v.Value
	}
	return ""
}

// ScrapeConfig renders scrape.yml: 2 s interval, one static target per node, addressed by container name.
func ScrapeConfig(lab string, targets []Target) []byte {
	var b strings.Builder
	b.WriteString("# Generated by `mira lab start`. Do not edit.\nglobal:\n  scrape_interval: " + ScrapeInterval +
		"\n  scrape_timeout: 1500ms\nscrape_configs:\n")
	for _, job := range []struct {
		name string
		port int
	}{{"mira-switch", SwitchPort}, {"mira-host", HostPort}} {
		var ts []Target
		for _, t := range targets {
			if t.Port == job.port {
				ts = append(ts, t)
			}
		}
		if len(ts) == 0 {
			continue
		}
		b.WriteString("  - job_name: " + job.name + "\n    static_configs:\n")
		for _, t := range ts {
			fmt.Fprintf(&b, "      - targets: [\"%s:%d\"]\n        labels: {node: \"%s\", lab: \"%s\"}\n",
				containerName(lab, t.Node), t.Port, t.Node, lab)
		}
	}
	return []byte(b.String())
}

// Datasource renders the Grafana datasource provisioning file.
func Datasource(lab string) []byte {
	return []byte("apiVersion: 1\ndatasources:\n  - uid: mira-vm\n    name: mira-vm\n    type: prometheus\n    access: proxy\n" +
		"    url: http://" + containerName(lab, vmNode) + ":" + strconv.Itoa(vmPort) + "\n    isDefault: true\n    editable: false\n")
}

// DashboardProvider renders the Grafana dashboards provider file.
func DashboardProvider() []byte {
	return []byte("apiVersion: 1\nproviders:\n  - name: mira\n    type: file\n    allowUiUpdates: false\n    options:\n" +
		"      path: " + dashMount + "\n      foldersFromFilesStructure: false\n")
}

func scalar(s string) *yaml.Node { return &yaml.Node{Kind: yaml.ScalarNode, Tag: "!!str", Value: s} }

// mustNode builds a block-style mapping with the given key order (sorted for nested maps).
func mustNode(m map[string]any, order ...string) *yaml.Node {
	n := &yaml.Node{Kind: yaml.MappingNode, Tag: "!!map"}
	for _, k := range order {
		n.Content = append(n.Content, scalar(k), valueNode(m[k]))
	}
	return n
}

func valueNode(v any) *yaml.Node {
	switch t := v.(type) {
	case string:
		n := scalar(t)
		if t == "true" || t == "false" {
			n.Style = yaml.DoubleQuotedStyle
		}
		return n
	case []string:
		n := &yaml.Node{Kind: yaml.SequenceNode, Tag: "!!seq"}
		for _, s := range t {
			e := scalar(s)
			e.Style = yaml.DoubleQuotedStyle
			n.Content = append(n.Content, e)
		}
		return n
	case map[string]string:
		keys := make([]string, 0, len(t))
		for k := range t {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		n := &yaml.Node{Kind: yaml.MappingNode, Tag: "!!map"}
		for _, k := range keys {
			val := scalar(t[k])
			val.Style = yaml.DoubleQuotedStyle
			n.Content = append(n.Content, scalar(k), val)
		}
		return n
	}
	panic(fmt.Sprintf("telemetry: unsupported yaml value %T", v))
}

func mapGet(n *yaml.Node, key string) *yaml.Node {
	if n == nil || n.Kind != yaml.MappingNode {
		return nil
	}
	for i := 0; i+1 < len(n.Content); i += 2 {
		if n.Content[i].Value == key {
			return n.Content[i+1]
		}
	}
	return nil
}
