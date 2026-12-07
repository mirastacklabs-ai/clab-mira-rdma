// SPDX-License-Identifier: Apache-2.0

// Package ibfab generates InfiniBand fabrics (fat-tree, dragonfly) as ibsim net files, with deterministic GUIDs
// and LIDs, plus the root_guids file OpenSM's updn and ftree engines read.
package ibfab

import (
	"bytes"
	"fmt"
	"sort"
)

const (
	switchGUIDBase = 0x0002c90200000000 // switch node GUID = base + class*0x100 + index
	caGUIDBase     = 0x0002c90300000000 // CA node GUID = base + 0x10*host number; port 1 GUID = node GUID + 1
	maxPerClass    = 255
	speed          = "4xEDR"
)

type kind int

const (
	kSwitch kind = iota
	kHCA
)

type endpoint struct {
	node *node
	port int
}

type node struct {
	kind  kind
	name  string // NodeDescription, e.g. "leaf1" or "host1 HCA-1"
	guid  uint64 // node GUID (switch GUID, or CA GUID)
	lid   int
	ports map[int]endpoint
}

// portGUID is the GUID of port 1 for a CA (ibsim hands out caguid+1), the node GUID for a switch.
func (n *node) portGUID() uint64 {
	if n.kind == kHCA {
		return n.guid + 1
	}
	return n.guid
}

func (n *node) id() string {
	if n.kind == kHCA {
		return fmt.Sprintf("H-%016x", n.guid)
	}
	return fmt.Sprintf("S-%016x", n.guid)
}

// Fabric is a generated topology.
type Fabric struct {
	switches []*node
	hcas     []*node
	roots    []*node
}

func (f *Fabric) addSwitch(name string, class, idx int) *node {
	n := &node{kind: kSwitch, name: name, guid: switchGUIDBase + uint64(class)*0x100 + uint64(idx), ports: map[int]endpoint{}}
	f.switches = append(f.switches, n)
	return n
}

func (f *Fabric) addHCA(sw *node, swPort int) *node {
	num := len(f.hcas) + 1
	h := &node{kind: kHCA, name: fmt.Sprintf("host%d HCA-1", num), guid: caGUIDBase + 0x10*uint64(num), ports: map[int]endpoint{}}
	f.hcas = append(f.hcas, h)
	link(h, 1, sw, swPort)
	return h
}

func link(a *node, ap int, b *node, bp int) {
	a.ports[ap] = endpoint{b, bp}
	b.ports[bp] = endpoint{a, ap}
}

// assignLIDs numbers switches first (spines/routers in creation order), then CAs.
func (f *Fabric) assignLIDs() {
	lid := 1
	for _, n := range f.switches {
		n.lid = lid
		lid++
	}
	for _, n := range f.hcas {
		n.lid = lid
		lid++
	}
}

func checkRange(flag string, v int) error {
	if v < 1 || v > maxPerClass {
		return fmt.Errorf("--%s must be between 1 and %d (got %d)", flag, maxPerClass, v)
	}
	return nil
}

// FatTree builds a 2-level fat-tree: every leaf has H host ports (1..H) then one uplink to every spine (H+1..H+S);
// spine port j faces leaf j. Spines are the root switches.
func FatTree(spines, leaves, hcasPerLeaf int) (*Fabric, error) {
	for _, c := range []struct {
		n string
		v int
	}{{"spines", spines}, {"leaves", leaves}, {"hcas-per-leaf", hcasPerLeaf}} {
		if err := checkRange(c.n, c.v); err != nil {
			return nil, err
		}
	}
	f := &Fabric{}
	sp := make([]*node, spines)
	for s := range sp {
		sp[s] = f.addSwitch(fmt.Sprintf("spine%d", s+1), 1, s+1)
	}
	f.roots = append(f.roots, sp...)
	for l := 1; l <= leaves; l++ {
		leaf := f.addSwitch(fmt.Sprintf("leaf%d", l), 2, l)
		for p := 1; p <= hcasPerLeaf; p++ {
			f.addHCA(leaf, p)
		}
		for s := range sp {
			link(leaf, hcasPerLeaf+s+1, sp[s], l)
		}
	}
	f.assignLIDs()
	return f, nil
}

// Dragonfly builds G groups of R routers (full mesh inside a group, one global link between every pair of groups)
// with H hosts per router. On each router the ports are: hosts 1..H, then the local links in router order, then the
// global links in peer-group order. Group a's k-th peer group (ascending) attaches to router k mod R of group a.
// The root GUIDs are the routers of group 1.
func Dragonfly(groups, routers, hostsPerRouter int) (*Fabric, error) {
	for _, c := range []struct {
		n string
		v int
	}{{"groups", groups}, {"routers", routers}, {"hosts-per-router", hostsPerRouter}} {
		if err := checkRange(c.n, c.v); err != nil {
			return nil, err
		}
	}
	if groups*routers > maxPerClass {
		return nil, fmt.Errorf("groups x routers must be at most %d (got %d)", maxPerClass, groups*routers)
	}
	f := &Fabric{}
	rt := make([][]*node, groups)
	next := map[*node]int{} // next free port per router
	for g := range rt {
		for r := 0; r < routers; r++ {
			n := f.addSwitch(fmt.Sprintf("g%dr%d", g+1, r+1), 2, g*routers+r+1)
			rt[g] = append(rt[g], n)
			next[n] = 1
		}
	}
	for g := range rt {
		for _, n := range rt[g] {
			for h := 0; h < hostsPerRouter; h++ {
				f.addHCA(n, next[n])
				next[n]++
			}
		}
	}
	for g := range rt {
		for a := 0; a < routers; a++ {
			for b := a + 1; b < routers; b++ {
				link(rt[g][a], next[rt[g][a]], rt[g][b], next[rt[g][b]])
				next[rt[g][a]]++
				next[rt[g][b]]++
			}
		}
	}
	peer := func(a, b int) int { // index of group b among the peers of group a
		if b < a {
			return b
		}
		return b - 1
	}
	for a := 0; a < groups; a++ {
		for b := a + 1; b < groups; b++ {
			ra, rb := rt[a][peer(a, b)%routers], rt[b][peer(b, a)%routers]
			link(ra, next[ra], rb, next[rb])
			next[ra]++
			next[rb]++
		}
	}
	f.roots = append(f.roots, rt[0]...)
	f.assignLIDs()
	return f, nil
}

func (n *node) remote(p int) string {
	e := n.ports[p]
	if e.node.kind == kHCA {
		return fmt.Sprintf("%q[%d](%x)", e.node.id(), e.port, e.node.portGUID())
	}
	return fmt.Sprintf("%q[%d]", e.node.id(), e.port)
}

func sortedPorts(n *node) []int {
	ps := make([]int, 0, len(n.ports))
	for p := range n.ports {
		ps = append(ps, p)
	}
	sort.Ints(ps)
	return ps
}

// Net returns the ibsim net file (ibnetdiscover format; both directions of every link).
func (f *Fabric) Net() []byte {
	var b bytes.Buffer
	for _, n := range f.switches {
		ps := sortedPorts(n)
		fmt.Fprintf(&b, "switchguid=0x%016x\nSwitch %d %q  # %q base port 0 lid %d lmc 0\n", n.guid, ps[len(ps)-1], n.id(), n.name, n.lid)
		for _, p := range ps {
			e := n.ports[p]
			fmt.Fprintf(&b, "[%d] %s  # %q lid %d %s\n", p, n.remote(p), e.node.name, e.node.lid, speed)
		}
		b.WriteString("\n")
	}
	for i, n := range f.hcas {
		e := n.ports[1]
		fmt.Fprintf(&b, "caguid=0x%016x\nCa 1 %q  # %q\n[1](%x) %q[%d]  # lid %d lmc 0 %q lid %d %s\n", n.guid, n.id(), n.name,
			n.portGUID(), e.node.id(), e.port, n.lid, e.node.name, e.node.lid, speed)
		if i < len(f.hcas)-1 {
			b.WriteString("\n")
		}
	}
	return b.Bytes()
}

// RootGUIDs returns the root_guid_file content: one 0x node GUID per line (spines, or the routers of group 1).
func (f *Fabric) RootGUIDs() []byte {
	var b bytes.Buffer
	for _, n := range f.roots {
		fmt.Fprintf(&b, "0x%016x\n", n.guid)
	}
	return b.Bytes()
}
