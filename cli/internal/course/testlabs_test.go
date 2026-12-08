// SPDX-License-Identifier: Apache-2.0

package course

import (
	"testing/fstest"
	"time"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/labspec"
)

var t0 = time.Date(2026, 12, 8, 10, 0, 0, 0, time.UTC)

func mkLab(id, module, title string, requires []string, yaml string, tasks map[string][]string, order []string) *labspec.Lab {
	l := &labspec.Lab{FS: fstest.MapFS{"lab.yaml": {Data: []byte(yaml)}}}
	l.ID, l.Module, l.Title, l.Summary, l.Requires = id, module, title, "About "+title, requires
	for _, t := range order {
		l.Tasks = append(l.Tasks, labspec.Task{ID: t, Title: t})
		for _, c := range tasks[t] {
			l.Checks = append(l.Checks, labspec.Check{ID: c, Task: t})
		}
	}
	return l
}

// m3 has tasks t1 (c1, c2) and t2 (c3).
func m3() *labspec.Lab {
	return mkLab("m3-pfc-lossless", "M3", "PFC lossless", nil, "id: m3\n",
		map[string][]string{"t1": {"c1", "c2"}, "t2": {"c3"}}, []string{"t1", "t2"})
}

func m5() *labspec.Lab {
	return mkLab("m5-ecn-dcqcn", "M5", "ECN and DCQCN", []string{"m3-pfc-lossless"}, "id: m5\n",
		map[string][]string{"t1": {"d1"}}, []string{"t1"})
}

func m0() *labspec.Lab {
	return mkLab("m0-basics", "M0", "RDMA basics", nil, "id: m0\n",
		map[string][]string{"t1": {"b1"}}, []string{"t1"})
}
