// SPDX-License-Identifier: Apache-2.0

package ibfab

import (
	"bytes"
	"flag"
	"os"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
	"testing"
)

var update = flag.Bool("update", false, "rewrite the golden files")

func golden(t *testing.T, name string, got []byte) {
	t.Helper()
	p := filepath.Join("testdata", name)
	if *update {
		if err := os.MkdirAll("testdata", 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(p, got, 0o644); err != nil {
			t.Fatal(err)
		}
	}
	want, err := os.ReadFile(p)
	if err != nil {
		t.Fatalf("%v (run go test -update)", err)
	}
	if !bytes.Equal(got, want) {
		t.Errorf("%s differs from golden (run go test -update):\n%s", name, got)
	}
}

func TestGolden(t *testing.T) {
	ft, err := FatTree(2, 4, 2)
	if err != nil {
		t.Fatal(err)
	}
	golden(t, "fat-2-4-2.net", ft.Net())
	golden(t, "fat-2-4-2.root_guids", ft.RootGUIDs())
	df, err := Dragonfly(3, 2, 2)
	if err != nil {
		t.Fatal(err)
	}
	golden(t, "dragonfly-3-2-2.net", df.Net())
	golden(t, "dragonfly-3-2-2.root_guids", df.RootGUIDs())
}

// TestM9Fabric: the fabric shipped in lab M9 is exactly what the generator emits for its documented command.
func TestM9Fabric(t *testing.T) {
	f, err := FatTree(2, 4, 2)
	if err != nil {
		t.Fatal(err)
	}
	dir := filepath.Join("..", "..", "..", "labs", "m9-infiniband-mgmt")
	for file, want := range map[string][]byte{"fabric.net": f.Net(), "root_guids": f.RootGUIDs()} {
		got, err := os.ReadFile(filepath.Join(dir, file))
		if err != nil {
			t.Fatal(err)
		}
		if !bytes.Equal(got, want) {
			t.Errorf("%s differs from mira-ibfab fat-tree --spines 2 --leaves 4 --hcas-per-leaf 2", file)
		}
	}
}

func TestDeterministic(t *testing.T) {
	a, _ := Dragonfly(4, 3, 1)
	b, _ := Dragonfly(4, 3, 1)
	if !bytes.Equal(a.Net(), b.Net()) {
		t.Error("two runs differ")
	}
}

var (
	nodeLine = regexp.MustCompile(`^(?:Switch|Ca) (\d+) "([SH]-[0-9a-f]{16})"`)
	portLine = regexp.MustCompile(`^\[(\d+)\](?:\([0-9a-f]+\))? "([SH]-[0-9a-f]{16})"\[(\d+)\]`)
)

// TestSymmetric checks every link is listed from both ends, ports are unique and within the node's port count.
func TestSymmetric(t *testing.T) {
	for _, mk := range []func() (*Fabric, error){
		func() (*Fabric, error) { return FatTree(3, 5, 4) },
		func() (*Fabric, error) { return Dragonfly(5, 3, 2) },
		func() (*Fabric, error) { return Dragonfly(1, 1, 1) },
	} {
		f, err := mk()
		if err != nil {
			t.Fatal(err)
		}
		type end struct {
			id string
			p  int
		}
		links := map[end]end{}
		var cur string
		curPorts := 0
		for _, l := range strings.Split(string(f.Net()), "\n") {
			if m := nodeLine.FindStringSubmatch(l); m != nil {
				cur = m[2]
				curPorts, _ = strconv.Atoi(m[1])
				continue
			}
			m := portLine.FindStringSubmatch(l)
			if m == nil {
				continue
			}
			p, _ := strconv.Atoi(m[1])
			rp, _ := strconv.Atoi(m[3])
			if p > curPorts {
				t.Errorf("%s port %d above port count %d", cur, p, curPorts)
			}
			if _, dup := links[end{cur, p}]; dup {
				t.Errorf("%s port %d listed twice", cur, p)
			}
			links[end{cur, p}] = end{m[2], rp}
		}
		if len(links) == 0 {
			t.Fatal("no links parsed")
		}
		for a, b := range links {
			if links[b] != a {
				t.Errorf("link %v -> %v has no reverse", a, b)
			}
		}
	}
}

func TestLimits(t *testing.T) {
	if _, err := FatTree(0, 4, 2); err == nil {
		t.Error("0 spines accepted")
	}
	if _, err := FatTree(2, 300, 2); err == nil {
		t.Error("300 leaves accepted")
	}
	if _, err := Dragonfly(20, 20, 1); err == nil {
		t.Error("400 routers accepted")
	}
}
