// SPDX-License-Identifier: Apache-2.0

// Package hostexporter renders the Prometheus text exposition of one mira-host: DCQCN agent (rpd.sock), PFC agent
// (mira-dcb), RDMA hw_counters and netdev statistics. Everything is read per scrape; nothing is cached (spec P5 §3).
package hostexporter

import (
	"sort"
	"strings"
)

type sample struct {
	labels string // already rendered, "" or {a="b",...}
	value  string
}

type family struct {
	help    string
	typ     string
	samples []sample
}

// registry collects metric families and renders them sorted by name, then by label string.
type registry struct {
	fams map[string]*family
}

func newRegistry() *registry { return &registry{fams: map[string]*family{}} }

func (r *registry) add(name, typ, help, value string, labels ...string) {
	f := r.fams[name]
	if f == nil {
		f = &family{help: help, typ: typ}
		r.fams[name] = f
	}
	f.samples = append(f.samples, sample{labels: renderLabels(labels), value: value})
}

// renderLabels takes name,value pairs, sorts by name and escapes the values.
func renderLabels(kv []string) string {
	if len(kv) == 0 {
		return ""
	}
	type pair struct{ k, v string }
	ps := make([]pair, 0, len(kv)/2)
	for i := 0; i+1 < len(kv); i += 2 {
		ps = append(ps, pair{kv[i], kv[i+1]})
	}
	sort.Slice(ps, func(i, j int) bool { return ps[i].k < ps[j].k })
	var b strings.Builder
	b.WriteByte('{')
	for i, p := range ps {
		if i > 0 {
			b.WriteByte(',')
		}
		b.WriteString(p.k)
		b.WriteString(`="`)
		b.WriteString(escapeLabel(p.v))
		b.WriteByte('"')
	}
	b.WriteByte('}')
	return b.String()
}

// escapeLabel escapes backslash, double quote and newline, as the text format requires.
func escapeLabel(s string) string {
	return strings.NewReplacer(`\`, `\\`, `"`, `\"`, "\n", `\n`).Replace(s)
}

func (r *registry) render() []byte {
	names := make([]string, 0, len(r.fams))
	for n := range r.fams {
		names = append(names, n)
	}
	sort.Strings(names)
	var b strings.Builder
	for _, n := range names {
		f := r.fams[n]
		b.WriteString("# HELP " + n + " " + strings.NewReplacer(`\`, `\\`, "\n", `\n`).Replace(f.help) + "\n")
		b.WriteString("# TYPE " + n + " " + f.typ + "\n")
		sort.Slice(f.samples, func(i, j int) bool { return f.samples[i].labels < f.samples[j].labels })
		for _, s := range f.samples {
			b.WriteString(n + s.labels + " " + s.value + "\n")
		}
	}
	return []byte(b.String())
}
