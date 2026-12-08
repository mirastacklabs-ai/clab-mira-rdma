// SPDX-License-Identifier: Apache-2.0

// Package course keeps the learner's progress across labs, builds the curriculum map and exports a summary.
// It is pure: no docker, no network. The caller (the lab engine) serialises access under its own lock.
package course

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"time"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/labspec"
)

// Version is the progress file schema version this build reads and writes.
const Version = 1

// MaxGap caps the time credited between two consecutive events of the same lab.
const MaxGap = 15 * time.Minute

// Lab status values.
const (
	NotStarted = "not_started"
	InProgress = "in_progress"
	Done       = "done"
)

// By says who earned a pass.
type By string

// The ways a check can be passed. A pass during a demonstration or a replay is never ByLearner.
const (
	ByLearner  By = "learner"
	ByAssisted By = "assisted"
	ByReplayed By = "replayed"
)

// CheckProgress is what is remembered about one check.
type CheckProgress struct {
	Passed   *time.Time `json:"passed,omitempty"`
	By       By         `json:"by,omitempty"`
	Hints    int        `json:"hints"`
	Attempts int        `json:"attempts"`
}

// LabProgress is what is remembered about one lab.
type LabProgress struct {
	Status      string
	Started     time.Time
	LastActive  time.Time
	TimeActive  time.Duration
	CurrentTask string
	LabDigest   string
	Checks      map[string]*CheckProgress
}

type labProgressJSON struct {
	Status      string                    `json:"status"`
	Started     time.Time                 `json:"started"`
	LastActive  time.Time                 `json:"last_active"`
	TimeActive  int64                     `json:"time_active"` // seconds
	CurrentTask string                    `json:"current_task"`
	LabDigest   string                    `json:"lab_digest"`
	Checks      map[string]*CheckProgress `json:"checks"`
}

// MarshalJSON writes snake_case keys and time_active in seconds.
func (lp LabProgress) MarshalJSON() ([]byte, error) {
	return json.Marshal(labProgressJSON{lp.Status, lp.Started, lp.LastActive, int64(lp.TimeActive / time.Second),
		lp.CurrentTask, lp.LabDigest, lp.Checks})
}

// UnmarshalJSON reads what MarshalJSON writes.
func (lp *LabProgress) UnmarshalJSON(b []byte) error {
	var j labProgressJSON
	if err := json.Unmarshal(b, &j); err != nil {
		return err
	}
	*lp = LabProgress{j.Status, j.Started, j.LastActive, time.Duration(j.TimeActive) * time.Second,
		j.CurrentTask, j.LabDigest, j.Checks}
	return nil
}

// Progress is the content of progress.json.
type Progress struct {
	Version int                     `json:"version"`
	Labs    map[string]*LabProgress `json:"labs"`
	// ReadOnly is set when the file was written by a newer version: it is read but never saved.
	ReadOnly bool `json:"-"`
}

// NewProgress returns an empty progress.
func NewProgress() *Progress { return &Progress{Version: Version, Labs: map[string]*LabProgress{}} }

// File reads and writes the progress file.
type File struct{ Path string }

// Load returns the progress; a missing file is an empty progress. A file with a newer version loads read-only.
func (f File) Load() (*Progress, error) {
	data, err := os.ReadFile(f.Path)
	if errors.Is(err, fs.ErrNotExist) {
		return NewProgress(), nil
	}
	if err != nil {
		return nil, err
	}
	p := NewProgress()
	if err := json.Unmarshal(data, p); err != nil {
		return nil, fmt.Errorf("%s is not valid progress data (%v); move it aside to start fresh", f.Path, err)
	}
	if p.Labs == nil {
		p.Labs = map[string]*LabProgress{}
	}
	if p.Version > Version {
		p.ReadOnly = true
	}
	for _, lp := range p.Labs {
		if lp != nil && lp.Checks == nil {
			lp.Checks = map[string]*CheckProgress{}
		}
	}
	return p, nil
}

// Save writes the progress atomically (temp file in the same directory, then rename).
func (f File) Save(p *Progress) error {
	if p.ReadOnly {
		return fmt.Errorf("%s was written by a newer mira (version %d); not overwriting it", f.Path, p.Version)
	}
	p.Version = Version
	data, err := json.MarshalIndent(p, "", "  ")
	if err != nil {
		return err
	}
	dir := filepath.Dir(f.Path)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	tmp, err := os.CreateTemp(dir, ".progress-*.tmp")
	if err != nil {
		return err
	}
	defer func() { _ = os.Remove(tmp.Name()) }() // no-op after a successful rename
	if _, err := tmp.Write(append(data, '\n')); err != nil {
		_ = tmp.Close()
		return err
	}
	if err := tmp.Sync(); err != nil {
		_ = tmp.Close()
		return err
	}
	if err := tmp.Close(); err != nil {
		return err
	}
	return os.Rename(tmp.Name(), f.Path)
}

// LabDigest is the first 12 hex digits of the sha256 of the lab's lab.yaml.
func LabDigest(l *labspec.Lab) string {
	data, err := fs.ReadFile(l.FS, "lab.yaml")
	if err != nil {
		return ""
	}
	sum := sha256.Sum256(data)
	return hex.EncodeToString(sum[:])[:12]
}

func (p *Progress) lab(l *labspec.Lab) *LabProgress {
	if p.Labs == nil {
		p.Labs = map[string]*LabProgress{}
	}
	lp := p.Labs[l.ID]
	if lp == nil {
		lp = &LabProgress{Status: NotStarted}
		p.Labs[l.ID] = lp
	}
	if lp.Checks == nil {
		lp.Checks = map[string]*CheckProgress{}
	}
	return lp
}

func (lp *LabProgress) check(id string) *CheckProgress {
	c := lp.Checks[id]
	if c == nil {
		c = &CheckProgress{}
		lp.Checks[id] = c
	}
	return c
}

func (lp *LabProgress) touch(now time.Time) {
	if lp.Started.IsZero() {
		lp.Started = now
	}
	if !lp.LastActive.IsZero() && now.After(lp.LastActive) {
		lp.TimeActive += min(now.Sub(lp.LastActive), MaxGap)
	}
	if now.After(lp.LastActive) {
		lp.LastActive = now
	}
}

// Touch records an engine event for the lab: it credits the gap since the last event (capped) and refreshes status.
func (p *Progress) Touch(l *labspec.Lab, now time.Time) {
	p.lab(l).touch(now)
	p.Refresh(l)
}

// RecordCheck records a check verdict. The first pass wins: a later pass never changes who earned it or when.
func (p *Progress) RecordCheck(l *labspec.Lab, checkID string, pass bool, by By, now time.Time) {
	lp := p.lab(l)
	lp.touch(now)
	c := lp.check(checkID)
	c.Attempts++
	if pass && c.Passed == nil {
		t := now
		c.Passed, c.By = &t, by
	}
	p.Refresh(l)
}

// RecordHint records that n hints of the check have been revealed; the maximum is kept.
func (p *Progress) RecordHint(l *labspec.Lab, checkID string, n int, now time.Time) {
	lp := p.lab(l)
	lp.touch(now)
	if c := lp.check(checkID); n > c.Hints {
		c.Hints = n
	}
	p.Refresh(l)
}

// ClearTask drops the assisted and replayed passes of the task's checks so the learner can earn them.
func (p *Progress) ClearTask(l *labspec.Lab, taskID string) {
	lp := p.lab(l)
	for _, ck := range l.Checks {
		if ck.Task != taskID {
			continue
		}
		if c := lp.Checks[ck.ID]; c != nil && c.Passed != nil && c.By != ByLearner {
			c.Passed, c.By = nil, ""
		}
	}
	p.Refresh(l)
}

func (lp *LabProgress) passed(id string) bool {
	c := lp.Checks[id]
	return c != nil && c.Passed != nil
}

// Refresh recomputes status, current task and digest from the checks of the lab.
func (p *Progress) Refresh(l *labspec.Lab) {
	lp := p.lab(l)
	lp.LabDigest = LabDigest(l)
	lp.CurrentTask = ""
	missing, any := 0, false
	for _, ck := range l.Checks {
		if lp.passed(ck.ID) {
			any = true
		} else {
			missing++
		}
	}
	switch {
	case len(l.Checks) > 0 && missing == 0:
		lp.Status = Done
		return
	case any || !lp.Started.IsZero():
		lp.Status = InProgress
	default:
		lp.Status = NotStarted
		return
	}
	for _, t := range l.Tasks {
		for _, ck := range l.Checks {
			if ck.Task == t.ID && !lp.passed(ck.ID) {
				lp.CurrentTask = t.ID
				return
			}
		}
	}
}
