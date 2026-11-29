// SPDX-License-Identifier: Apache-2.0

package doctor

import (
	"bytes"
	"encoding/json"
	"flag"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

var update = flag.Bool("update", false, "rewrite golden files")

func golden(t *testing.T, name string, got []byte) {
	t.Helper()
	p := filepath.Join("testdata", name)
	if *update {
		if err := os.WriteFile(p, got, 0o644); err != nil {
			t.Fatal(err)
		}
	}
	want, err := os.ReadFile(p)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(got, want) {
		t.Errorf("%s mismatch\n--- got ---\n%s\n--- want ---\n%s", name, got, want)
	}
}

// mixedHost yields a PASS, WARN and FAIL mix.
func mixedHost() *fake {
	f := healthy()
	delete(f.fsys, "sys/module/siw/x")
	delete(f.fsys, "sys/module/rdma_rxe/x")
	f.fsys["lib/modules/6.8.0-45-generic/modules.dep"] = file("kernel/a/rdma_rxe.ko: \n")
	f.tools["containerlab"] = false
	f.mem = 8 << 30
	return f
}

func TestJSONGolden(t *testing.T) {
	var b bytes.Buffer
	if err := WriteJSON(&b, Run(mixedHost())); err != nil {
		t.Fatal(err)
	}
	golden(t, "mixed.json.golden", b.Bytes())

	var back map[string]json.RawMessage
	if err := json.Unmarshal(b.Bytes(), &back); err != nil {
		t.Fatal(err)
	}
	if len(back) != 2 || back["checks"] == nil || back["summary"] == nil {
		t.Errorf("unexpected top-level keys: %v", back)
	}
}

func TestTableGolden(t *testing.T) {
	var b bytes.Buffer
	if err := WriteTable(&b, Run(mixedHost()), false); err != nil {
		t.Fatal(err)
	}
	golden(t, "mixed.table.golden", b.Bytes())
}

func TestTableColor(t *testing.T) {
	var plain, colored bytes.Buffer
	rep := Run(mixedHost())
	_ = WriteTable(&plain, rep, false)
	_ = WriteTable(&colored, rep, true)
	if strings.Contains(plain.String(), "\x1b[") {
		t.Error("plain output has escapes")
	}
	if !strings.Contains(colored.String(), "\x1b[31mFAIL") {
		t.Error("colored output lacks red FAIL")
	}
}
