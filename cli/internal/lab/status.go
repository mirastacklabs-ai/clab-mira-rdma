// SPDX-License-Identifier: Apache-2.0

package lab

import (
	"context"
	"io"
	"io/fs"
	"regexp"
	"strconv"
	"time"
)

// Check result values in StatusDoc.
const (
	ResultPass    = "pass"
	ResultFail    = "fail"
	ResultUnknown = "unknown"
)

// StatusDoc is the machine-readable state of the active lab (`mira lab status --json`, panel /api/status).
type StatusDoc struct {
	Lab         string    `json:"lab"`
	Title       string    `json:"title"`
	Name        string    `json:"name"`
	Context     string    `json:"context"`
	Started     time.Time `json:"started"`
	Telemetry   bool      `json:"telemetry"`
	GrafanaURL  string    `json:"grafana_url,omitempty"`
	CurrentTask string    `json:"current_task"` // first task with a check that is not passing; "" when all pass
	Tasks       []TaskDoc `json:"tasks"`
}

// TaskDoc is one task with its checks.
type TaskDoc struct {
	ID     string     `json:"id"`
	Title  string     `json:"title"`
	Readme string     `json:"readme,omitempty"` // the task's section of the lab README, when it splits cleanly
	Checks []CheckDoc `json:"checks"`
}

// CheckDoc is one check with its last result.
type CheckDoc struct {
	ID         string     `json:"id"`
	Desc       string     `json:"desc"`
	Result     string     `json:"result"` // pass | fail | unknown
	Reason     string     `json:"reason,omitempty"`
	Time       *time.Time `json:"time,omitempty"`
	Hints      int        `json:"hints"`       // revealed so far
	HintsTotal int        `json:"hints_total"` // available
}

// StatusDoc builds the status document of the active lab. It never touches docker.
func (e *Engine) StatusDoc() (*StatusDoc, error) {
	_, a, l, err := e.active()
	if err != nil {
		return nil, err
	}
	d := &StatusDoc{Lab: l.ID, Title: l.Title, Name: a.Name, Context: a.Context, Started: a.Started,
		Telemetry: a.Telemetry, Tasks: []TaskDoc{}}
	if ValidGrafanaURL(a.GrafanaURL) {
		d.GrafanaURL = a.GrafanaURL
	}
	readme := splitReadme(l.FS, len(l.Tasks))
	for i, t := range l.Tasks {
		td := TaskDoc{ID: t.ID, Title: t.Title, Checks: []CheckDoc{}}
		if readme != nil {
			td.Readme = readme[i]
		}
		for _, c := range l.Checks {
			if c.Task != t.ID {
				continue
			}
			cd := CheckDoc{ID: c.ID, Desc: c.Desc, Result: ResultUnknown, Hints: a.Hints[c.ID], HintsTotal: len(c.Hints)}
			if r, ok := a.Results[c.ID]; ok {
				tm := r.Time
				cd.Time, cd.Reason = &tm, r.Reason
				cd.Result = ResultFail
				if r.Pass {
					cd.Result = ResultPass
				}
			}
			if cd.Result != ResultPass && d.CurrentTask == "" {
				d.CurrentTask = t.ID
			}
			td.Checks = append(td.Checks, cd)
		}
		d.Tasks = append(d.Tasks, td)
	}
	return d, nil
}

// WriteStatusJSON prints the status document.
func (e *Engine) WriteStatusJSON(w io.Writer) error {
	d, err := e.StatusDoc()
	if err != nil {
		return err
	}
	return writeJSON(w, d)
}

// HintText reveals the next hint (same code and counter as `mira lab hint`) and returns what it printed.
func (e *Engine) HintText(ctx context.Context, checkID string) (string, error) {
	var b cappedBuf
	c := *e
	c.Out = &b
	err := c.Hint(ctx, checkID) // records the hint in progress like `mira lab hint`
	e.warned = c.warned
	return b.String(), err
}

// HintAllText is HintText for every hint of the check (the whole ladder is recorded as revealed).
func (e *Engine) HintAllText(ctx context.Context, checkID string) (string, error) {
	var b cappedBuf
	c := *e
	c.Out = &b
	err := c.HintAll(ctx, checkID)
	e.warned = c.warned
	return b.String(), err
}

// maxHintBytes caps the captured output of a hint (a hint is a few lines; the cap is a safety net).
const maxHintBytes = 64 << 10

// cappedBuf collects written bytes up to maxHintBytes and silently drops the rest.
type cappedBuf struct{ b []byte }

func (c *cappedBuf) Write(p []byte) (int, error) {
	if room := maxHintBytes - len(c.b); room > 0 {
		c.b = append(c.b, p[:min(len(p), room)]...)
	}
	return len(p), nil
}
func (c *cappedBuf) String() string { return string(c.b) }

var (
	taskHeading    = regexp.MustCompile(`(?m)^## Task (\d+)\b`)
	sectionHeading = regexp.MustCompile(`(?m)^## `)
	grafanaURLRe   = regexp.MustCompile(`^http://(127\.0\.0\.1|localhost):\d{1,5}$`)
)

// ValidGrafanaURL reports whether u is a loopback Grafana URL (http, 127.0.0.1 or localhost, a port, no path).
func ValidGrafanaURL(u string) bool { return grafanaURLRe.MatchString(u) }

// splitReadme cuts README.md at its "## Task N" headings. It returns nil unless the headings are exactly 1..n in
// order, one per task, so a lab whose README does not follow the convention just shows task titles.
func splitReadme(fsys fs.FS, n int) []string {
	if fsys == nil || n == 0 {
		return nil
	}
	data, err := fs.ReadFile(fsys, "README.md")
	if err != nil {
		return nil
	}
	idx := taskHeading.FindAllSubmatchIndex(data, -1)
	if len(idx) != n {
		return nil
	}
	out := make([]string, n)
	for i, m := range idx {
		if num, _ := strconv.Atoi(string(data[m[2]:m[3]])); num != i+1 {
			return nil
		}
		end := len(data)
		if i+1 < n {
			end = idx[i+1][0]
		} else if j := sectionHeading.FindIndex(data[m[1]:]); j != nil {
			end = m[1] + j[0] // the last task stops at the next section (What's real vs modelled)
		}
		out[i] = string(data[m[0]:end])
	}
	return out
}
