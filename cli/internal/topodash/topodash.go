// SPDX-License-Identifier: Apache-2.0

// Package topodash generates the live-overlay Grafana dashboard of plan P5 (spec §5): one Canvas panel with an
// element per lab node and a connection per link. The connection colour and width are bound to the link's utilisation
// (a query field), the P/E/D/C badges show 10 s event rates, and node colour shows a PFC watchdog storm. The output is
// a pure function of the topology file, the optional annotations file, the lab name and the port speed.
package topodash

import (
	"encoding/json"
	"errors"
	"fmt"
	"math"
	"sort"
	"strconv"
	"strings"

	"gopkg.in/yaml.v3"
)

const (
	// UID is the dashboard uid (the lab panel and the other dashboards link to it).
	UID = "mira-topology"

	switchPort = 9101
	hostPort   = 9102

	nodeW, nodeH       = 120.0, 60.0
	letterW, valueW    = 16.0, 52.0
	badgeW, badgeH     = letterW + valueW, 18.0
	grey               = "#808080"
	colSwitch, colHost = "#2b6cb0", "#4a5568"
)

// Options is the input of Generate.
type Options struct {
	Lab         string // containerlab lab name; container names are clab-<Lab>-<node>
	PortSpeed   int    // simulated switch port speed in Mb/s (D26)
	Topology    []byte // .clab.yml (the telemetry nodes vm and grafana are skipped)
	Annotations []byte // optional <topology>.annotations.json (TopoViewer format); may be empty
}

// Node is one lab node.
type Node struct {
	Name     string
	Image    string
	Icon     string // graph-icon label: "switch", "host" or ""
	IsSwitch bool   // layout tier
	MiraSw   bool   // runs mira-swd: has switch port counters
	MiraHost bool   // runs the host exporter
}

// Link is one link between two node:interface endpoints.
type Link struct {
	A, B         string
	APort, BPort string // as written in the topology (ethN)
}

// Pos is a point in canvas pixels.
type Pos struct{ X, Y float64 }

// EthernetName maps a containerlab interface name to the swd port name: ethN -> Ethernet{4(N-1)} (naming.rs).
func EthernetName(alias string) (string, bool) {
	s, ok := strings.CutPrefix(alias, "eth")
	if !ok || s == "" || (len(s) > 1 && s[0] == '0') {
		return "", false
	}
	n, err := strconv.Atoi(s)
	if err != nil || n < 1 || n > 4096 {
		return "", false
	}
	return "Ethernet" + strconv.Itoa(4*(n-1)), true
}

// Parse reads the nodes (in topology order, without the telemetry nodes) and the links of a topology file.
func Parse(topo []byte) ([]Node, []Link, error) {
	var doc struct {
		Topology struct {
			Defaults struct {
				Image string `yaml:"image"`
			} `yaml:"defaults"`
			Nodes yaml.Node `yaml:"nodes"`
			Links []struct {
				Endpoints []string `yaml:"endpoints"`
			} `yaml:"links"`
		} `yaml:"topology"`
	}
	if err := yaml.Unmarshal(topo, &doc); err != nil {
		return nil, nil, err
	}
	nn := &doc.Topology.Nodes
	if nn.Kind != yaml.MappingNode {
		return nil, nil, errors.New("topology has no topology.nodes map")
	}
	var nodes []Node
	for i := 0; i+1 < len(nn.Content); i += 2 {
		name := nn.Content[i].Value
		if name == "vm" || name == "grafana" {
			continue
		}
		var body struct {
			Image  string            `yaml:"image"`
			Labels map[string]string `yaml:"labels"`
		}
		if err := nn.Content[i+1].Decode(&body); err != nil {
			return nil, nil, fmt.Errorf("node %s: %w", name, err)
		}
		img := body.Image
		if img == "" {
			img = doc.Topology.Defaults.Image
		}
		n := Node{Name: name, Image: img, Icon: body.Labels["graph-icon"]}
		n.MiraSw = strings.Contains(img, "mira-switch")
		n.MiraHost = strings.Contains(img, "mira-host")
		n.IsSwitch = n.MiraSw || n.Icon == "switch"
		nodes = append(nodes, n)
	}
	var links []Link
	for _, l := range doc.Topology.Links {
		if len(l.Endpoints) != 2 {
			continue
		}
		a, ap, ok1 := strings.Cut(l.Endpoints[0], ":")
		b, bp, ok2 := strings.Cut(l.Endpoints[1], ":")
		if !ok1 || !ok2 {
			continue
		}
		links = append(links, Link{A: a, B: b, APort: ap, BPort: bp})
	}
	return nodes, links, nil
}

// FallbackLayout places switches in a top row and hosts in a row below, in topology order, centred on a common axis.
// Positions are element centres.
func FallbackLayout(nodes []Node) map[string]Pos {
	const gap, topY, rowGap = 200.0, 100.0, 200.0
	var sw, hs []string
	for _, n := range nodes {
		if n.IsSwitch {
			sw = append(sw, n.Name)
		} else {
			hs = append(hs, n.Name)
		}
	}
	width := gap * float64(max(len(sw), len(hs), 1)-1)
	out := map[string]Pos{}
	row := func(names []string, y float64) {
		x0 := 80 + (width-gap*float64(len(names)-1))/2
		for i, n := range names {
			out[n] = Pos{x0 + gap*float64(i), y}
		}
	}
	row(sw, topY)
	y := topY + rowGap
	if len(sw) == 0 {
		y = topY
	}
	row(hs, y)
	return out
}

// annotationPositions reads node positions (centres) from a TopoViewer annotations file.
func annotationPositions(b []byte) (map[string]Pos, error) {
	out := map[string]Pos{}
	if len(strings.TrimSpace(string(b))) == 0 {
		return out, nil
	}
	var a struct {
		NodeAnnotations []struct {
			ID       string `json:"id"`
			Position *struct {
				X float64 `json:"x"`
				Y float64 `json:"y"`
			} `json:"position"`
		} `json:"nodeAnnotations"`
	}
	if err := json.Unmarshal(b, &a); err != nil {
		return nil, fmt.Errorf("annotations: %w", err)
	}
	for _, n := range a.NodeAnnotations {
		if n.Position != nil {
			out[n.ID] = Pos{n.Position.X, n.Position.Y}
		}
	}
	return out, nil
}

type obj = map[string]any

func ds() obj { return obj{"type": "prometheus", "uid": "mira-vm"} }

// field names are unique and deterministic: <kind>_<node>_<ethN> (kind U link utilisation, P, E, D badges) etc.
func linkField(l Link) string { return "util_" + l.A + "_" + l.APort + "_" + l.B + "_" + l.BPort }

func clean(s string) string {
	return strings.Map(func(r rune) rune {
		if r == '-' || r == '_' || r >= '0' && r <= '9' || r >= 'a' && r <= 'z' || r >= 'A' && r <= 'Z' {
			return r
		}
		return '_'
	}, s)
}

type gen struct {
	o       Options
	targets []obj
	ids     int
	over    []obj
}

func (g *gen) query(field, expr string) {
	g.ids++
	g.targets = append(g.targets, obj{
		"refId": fmt.Sprintf("Q%03d", g.ids), "datasource": ds(), "expr": expr, "legendFormat": field,
		"range": true, "interval": "2s",
	})
}

func (g *gen) override(field string, props ...obj) {
	g.over = append(g.over, obj{"matcher": obj{"id": "byName", "options": field}, "properties": props})
}

func prop(id string, v any) obj { return obj{"id": id, "value": v} }

func sel(node, port string) string {
	if port == "" {
		return fmt.Sprintf(`node=%q`, node)
	}
	return fmt.Sprintf(`node=%q,port=%q`, node, port)
}

// badge adds a badge: a coloured letter element and a value element, each bound to its own field (so both are
// empty at zero). The value is a short SI rate with one decimal ("3.5 K"); at is the badge centre.
func (g *gen) badge(elems *[]obj, name, letter, color, expr string, at Pos) {
	hide := []obj{
		{"type": "special", "options": obj{"match": "null+nan", "result": obj{"text": "", "index": 0}}},
		{"type": "range", "options": obj{"from": 0, "to": 0.05, "result": obj{"text": "", "index": 1}}},
	}
	text := func(field, align string, left, width float64, size int) obj {
		return obj{
			"type": "rectangle", "name": field,
			"config": obj{"text": obj{"mode": "field", "field": field}, "align": align, "valign": "middle",
				"color": obj{"fixed": color}, "size": size},
			"background": obj{"color": obj{"fixed": "transparent"}},
			"border":     obj{"color": obj{"fixed": "transparent"}},
			"constraint": obj{"horizontal": "left", "vertical": "top"},
			"placement":  obj{"left": px(left), "top": px(at.Y - badgeH/2), "width": width, "height": badgeH},
		}
	}
	x0 := at.X - badgeW/2
	lf := "L" + name // letter field: its mapping shows the letter whenever the rate is above zero
	g.query(lf, expr)
	g.override(lf,
		prop("unit", "none"), prop("decimals", 1),
		prop("color", obj{"mode": "fixed", "fixedColor": color}),
		prop("mappings", []obj{
			{"type": "special", "options": obj{"match": "null+nan", "result": obj{"text": "", "index": 0}}},
			{"type": "range", "options": obj{"from": 0, "to": 0.05, "result": obj{"text": "", "index": 1}}},
			{"type": "range", "options": obj{"from": 0.05, "to": 1e18, "result": obj{"text": letter, "index": 2}}},
		}))
	g.query(name, expr)
	g.override(name,
		prop("unit", "short"), prop("decimals", 1),
		prop("color", obj{"mode": "fixed", "fixedColor": color}),
		prop("mappings", hide))
	*elems = append(*elems, text(lf, "right", x0, letterW, 13), text(name, "left", x0+letterW+3, valueW, 12))
}

func px(v float64) float64 { return math.Max(0, math.Round(v)) }

// Generate renders the dashboard JSON.
func Generate(o Options) ([]byte, error) {
	nodes, links, err := Parse(o.Topology)
	if err != nil {
		return nil, err
	}
	if len(nodes) == 0 {
		return nil, errors.New("topology has no lab nodes")
	}
	if o.PortSpeed <= 0 {
		return nil, fmt.Errorf("port speed must be positive, got %d", o.PortSpeed)
	}
	ann, err := annotationPositions(o.Annotations)
	if err != nil {
		return nil, err
	}
	fb := FallbackLayout(nodes)
	pos := map[string]Pos{}
	byName := map[string]Node{}
	for _, n := range nodes {
		byName[n.Name] = n
		if p, ok := ann[n.Name]; ok {
			pos[n.Name] = p
		} else {
			pos[n.Name] = fb[n.Name]
		}
	}
	g := &gen{o: o}
	conns := map[string][]obj{}
	var badges []obj
	cDone := map[string]bool{}

	for _, l := range links {
		if _, ok := byName[l.A]; !ok {
			return nil, fmt.Errorf("link %s:%s - %s:%s references an unknown node", l.A, l.APort, l.B, l.BPort)
		}
		if _, ok := byName[l.B]; !ok {
			return nil, fmt.Errorf("link %s:%s - %s:%s references an unknown node", l.A, l.APort, l.B, l.BPort)
		}
	}
	anch := spreadAnchors(links, pos)

	for li, l := range links {
		a, okA := byName[l.A]
		b, okB := byName[l.B]
		if !okA || !okB {
			return nil, fmt.Errorf("link %s:%s - %s:%s references an unknown node", l.A, l.APort, l.B, l.BPort)
		}
		// "none": utilisation is the busier direction, not a flow direction, so no arrowheads.
		conn := obj{"targetName": l.B, "path": "straight", "direction": "none"}
		sa, ta := anch[li][0], anch[li][1]
		conn["source"], conn["target"] = obj{"x": sa.x, "y": sa.y}, obj{"x": ta.x, "y": ta.y}
		pa, pb := anchorPoint(pos[l.A], sa), anchorPoint(pos[l.B], ta)
		var swEnd *Node
		var swPort string
		switch {
		case a.MiraSw:
			swEnd, swPort = &a, l.APort
		case b.MiraSw:
			swEnd, swPort = &b, l.BPort
		}
		eth, ok := EthernetName(swPort)
		if swEnd != nil && ok {
			f := linkField(l)
			sel := sel(swEnd.Name, eth)
			g.query(f, fmt.Sprintf(`100 * max(rate({__name__=~"mira_port_(rx|tx)_bytes_total",%s}[10s])) * 8 / (%d * 1e6)`, sel, o.PortSpeed))
			conn["color"] = obj{"field": f, "fixed": grey}
			conn["size"] = obj{"field": f, "fixed": 4, "min": 4, "max": 14}
		} else {
			conn["color"] = obj{"fixed": grey}
			conn["size"] = obj{"fixed": 3}
		}
		conns[l.A] = append(conns[l.A], conn)

		// Badges at each mira-switch port end, a C badge once per host.
		for _, end := range []struct {
			n, port, peer string
			sw            bool
		}{{a.Name, l.APort, l.B, a.MiraSw}, {b.Name, l.BPort, l.A, b.MiraSw}} {
			// Switch badges sit 50 % along the link from the switch end, a host's C badge 25 % from the host.
			from, to := pa, pb
			if end.n == l.B {
				from, to = pb, pa
			}
			if end.sw {
				e, ok := EthernetName(end.port)
				if !ok {
					continue
				}
				s := sel(end.n, e)
				tag := end.n + "_" + end.port
				c := badgeCentre(from, to, 0.5)
				g.badge(&badges, "P_"+tag, "P", "#f2495c",
					fmt.Sprintf(`(sum(rate(mira_pfc_tx_total{%s,type="xoff"}[10s])) or vector(0)) + (sum(rate(mira_pfc_rx_total{%s}[10s])) or vector(0))`, s, s),
					Pos{c.X, c.Y - badgeH - 1})
				g.badge(&badges, "E_"+tag, "E", "#ff9830",
					fmt.Sprintf(`sum(rate(mira_queue_ecn_marked_total{%s}[10s])) or vector(0)`, s), c)
				g.badge(&badges, "D_"+tag, "D", "#e0b400",
					fmt.Sprintf(`(sum(rate(mira_port_drops_total{%s}[10s])) or vector(0)) + (sum(rate(mira_queue_drops_total{%s}[10s])) or vector(0))`, s, s),
					Pos{c.X, c.Y + badgeH + 1})
			} else if byName[end.n].MiraHost && !cDone[end.n] {
				cDone[end.n] = true
				g.badge(&badges, "C_"+end.n, "C", "#5794f2",
					fmt.Sprintf(`sum(rate(mira_host_cnp_rx_total{%s}[10s])) or vector(0)`, sel(end.n, "")), badgeCentre(from, to, 0.25))
			}
		}
	}

	// Node elements.
	var elems []obj
	for _, n := range nodes {
		p := pos[n.Name]
		bg := obj{"fixed": colHost}
		if n.IsSwitch {
			bg = obj{"fixed": colSwitch}
		}
		if n.MiraSw {
			f := "storm_" + clean(n.Name)
			g.query(f, fmt.Sprintf(`max(mira_pfcwd_stormed{%s}) or vector(0)`, sel(n.Name, "")))
			g.override(f,
				prop("unit", "none"), prop("min", 0), prop("max", 1),
				prop("color", obj{"mode": "thresholds"}),
				prop("thresholds", obj{"mode": "absolute", "steps": []obj{{"color": colSwitch, "value": nil}, {"color": "#e02f44", "value": 1}}}))
			bg = obj{"field": f, "fixed": colSwitch}
		}
		dash, port := "mira-flow", hostPort
		varName := "host"
		if n.IsSwitch {
			dash, port, varName = "mira-fabric", switchPort, "switch"
		}
		url := fmt.Sprintf("/d/%s?${__url_time_range}&var-%s=clab-%s-%s:%d", dash, varName, o.Lab, n.Name, port)
		el := obj{
			"type": "rectangle", "name": n.Name,
			"config": obj{"text": obj{"mode": "fixed", "fixed": n.Name}, "align": "center", "valign": "middle",
				"color": obj{"fixed": "#ffffff"}, "size": 14},
			"background": obj{"color": bg},
			"border":     obj{"color": obj{"fixed": "#ffffff"}, "width": 1},
			"constraint": obj{"horizontal": "left", "vertical": "top"},
			"placement":  obj{"left": px(p.X - nodeW/2), "top": px(p.Y - nodeH/2), "width": nodeW, "height": nodeH},
			"links":      []obj{{"title": "Open " + map[bool]string{true: "Fabric", false: "Per-Flow"}[n.IsSwitch], "url": url, "targetBlank": false}},
		}
		if c := conns[n.Name]; len(c) > 0 {
			el["connections"] = c
		}
		elems = append(elems, el)
	}
	elems = append(elems, badges...)

	title := fmt.Sprintf("%s: link utilisation, %% of %d Mb/s sim (= %s real)", o.Lab, o.PortSpeed, realRate(o.PortSpeed))
	panel := obj{
		"id": 1, "type": "canvas", "title": title,
		"description": "P: PFC XOFF tx+rx /s. E: ECN marks /s. D: drops /s. C: CNPs received /s (10 s rates, hidden at zero). Red node: PFC watchdog storm. Click a node to open its dashboard.",
		"datasource":  ds(),
		"gridPos":     obj{"x": 0, "y": 0, "w": 24, "h": 18},
		"targets":     g.targets,
		"fieldConfig": obj{
			"defaults": obj{
				"unit": "percent", "min": 0, "max": 100, "decimals": 1,
				"color": obj{"mode": "thresholds"},
				"thresholds": obj{"mode": "absolute", "steps": []obj{
					{"color": "green", "value": nil}, {"color": "orange", "value": 50}, {"color": "red", "value": 90}}},
			},
			"overrides": g.over,
		},
		"options": obj{
			"inlineEditing": false, "showAdvancedTypes": false, "panZoom": false, "infinitePan": false,
			"root": obj{"type": "frame", "name": "Element 1",
				"background": obj{"color": obj{"fixed": "transparent"}},
				"border":     obj{"color": obj{"fixed": "transparent"}},
				"constraint": obj{"horizontal": "left", "vertical": "top"},
				"elements":   elems},
		},
	}
	dash := obj{
		"uid": UID, "title": o.Lab + " topology", "tags": []string{"mira"}, "schemaVersion": 42, "version": 1,
		"editable": false, "refresh": "2s", "time": obj{"from": "now-5m", "to": "now"},
		"timepicker":   obj{"refresh_intervals": []string{"2s", "5s", "10s", "30s"}},
		"graphTooltip": 0, "annotations": obj{"list": []obj{}}, "templating": obj{"list": []obj{}},
		"links": []obj{
			{"title": "Fabric", "type": "link", "url": "/d/mira-fabric", "keepTime": true, "icon": "dashboard"},
			{"title": "Lossless Health", "type": "link", "url": "/d/mira-lossless", "keepTime": true, "icon": "dashboard"},
			{"title": "Congestion Control", "type": "link", "url": "/d/mira-cc", "keepTime": true, "icon": "dashboard"},
			{"title": "Per-Flow", "type": "link", "url": "/d/mira-flow", "keepTime": true, "icon": "dashboard"},
		},
		"panels": []obj{panel},
	}
	out, err := json.MarshalIndent(dash, "", "  ")
	if err != nil {
		return nil, err
	}
	return append(out, '\n'), nil
}

func realRate(speedMbps int) string {
	g := float64(speedMbps) * 0.4 // plan D5: 1 Gb/s sim = 400G real
	if g == math.Trunc(g) {
		return fmt.Sprintf("%dG", int(g))
	}
	return fmt.Sprintf("%.1fG", g)
}

type anchor struct{ x, y float64 }

// side is the box side of a facing a link towards b: "r", "l", "t" or "b".
func side(a, b Pos) string {
	dx, dy := b.X-a.X, b.Y-a.Y
	if math.Abs(dx)*nodeH >= math.Abs(dy)*nodeW { // mostly horizontal
		if dx >= 0 {
			return "r"
		}
		return "l"
	}
	if dy >= 0 {
		return "b"
	}
	return "t"
}

// spreadAnchors returns the (source, target) anchors of every link (-1..1 on the element boxes). Each end sits on the
// box side facing its peer; the ends that share a side are spread evenly along it (central 80 %), ordered by the
// peer's position along that side (so the lines do not cross), ties by interface number. Canvas anchors: y = +1 is the
// top edge of the box and y = -1 the bottom edge (checked on Grafana 13.3.2).
func spreadAnchors(links []Link, pos map[string]Pos) [][2]anchor {
	type end struct {
		link, e int
		peer    Pos
		port    int
	}
	groups := map[string][]end{}
	sides := make([][2]string, len(links))
	num := func(p string) int { n, _ := strconv.Atoi(strings.TrimPrefix(p, "eth")); return n }
	for i, l := range links {
		sa, sb := side(pos[l.A], pos[l.B]), side(pos[l.B], pos[l.A])
		sides[i] = [2]string{sa, sb}
		groups[l.A+"|"+sa] = append(groups[l.A+"|"+sa], end{i, 0, pos[l.B], num(l.APort)})
		groups[l.B+"|"+sb] = append(groups[l.B+"|"+sb], end{i, 1, pos[l.A], num(l.BPort)})
	}
	out := make([][2]anchor, len(links))
	for key, es := range groups {
		sd := key[strings.LastIndex(key, "|")+1:]
		vertical := sd == "t" || sd == "b" // the box side runs horizontally
		sort.SliceStable(es, func(i, j int) bool {
			ci, cj := es[i].peer.X, es[j].peer.X
			if !vertical {
				ci, cj = es[i].peer.Y, es[j].peer.Y
			}
			if ci != cj {
				return ci < cj
			}
			return es[i].port < es[j].port
		})
		for k, e := range es {
			t := 0.0
			if len(es) > 1 {
				t = (2*float64(k)/float64(len(es)-1) - 1) * 0.8
			}
			var a anchor
			switch sd {
			case "r":
				a = anchor{1, -t} // peers further down get lower anchors
			case "l":
				a = anchor{-1, -t}
			case "b":
				a = anchor{t, -1}
			default:
				a = anchor{t, 1}
			}
			out[e.link][e.e] = a
		}
	}
	return out
}

// anchorPoint is the canvas pixel of an anchor on the box centred at p.
func anchorPoint(p Pos, a anchor) Pos {
	return Pos{p.X + a.x*nodeW/2, p.Y - a.y*nodeH/2}
}

// badgeCentre returns the centre of the badge stack for the link end at p towards q: frac of the way along the link
// and half a badge plus a margin to the side (up, or right when vertical), so the stack does not sit on the line.
func badgeCentre(p, q Pos, frac float64) Pos {
	dx, dy := q.X-p.X, q.Y-p.Y
	l := math.Hypot(dx, dy)
	if l == 0 {
		return p
	}
	nx, ny := -dy/l, dx/l
	if ny > 0 || (ny == 0 && nx < 0) {
		nx, ny = -nx, -ny
	}
	off := badgeW/2 + 8
	return Pos{p.X + frac*dx + off*nx, p.Y + frac*dy + off*ny}
}
