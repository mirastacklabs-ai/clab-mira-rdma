// SPDX-License-Identifier: Apache-2.0

// Package lab is the lab engine behind `mira lab`: start/check/hint/reset/solution/stop/verify.
package lab

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"time"
)

// Active is the running lab of one docker context.
type Active struct {
	Lab     string         `json:"lab"`
	Name    string         `json:"name"` // containerlab name
	Context string         `json:"context"`
	Started time.Time      `json:"started"`
	RunID   string         `json:"run_id,omitempty"` // run directory below the lab dir; fresh per start/reset
	Hints   map[string]int `json:"hints,omitempty"`  // check id -> hints revealed

	// Results holds the last result of every check that has run (P5, D71); absent in older state files.
	Results map[string]CheckRecord `json:"results,omitempty"`

	Telemetry  bool   `json:"telemetry,omitempty"`   // started with the vm and grafana nodes (P5)
	GrafanaURL string `json:"grafana_url,omitempty"` // where Grafana answers on the machine running mira
}

// CheckRecord is the last recorded result of one check.
type CheckRecord struct {
	Pass   bool      `json:"pass"`
	Reason string    `json:"reason,omitempty"`
	Time   time.Time `json:"time"`
}

// State is the content of $MIRA_HOME/state.json: at most one active lab per docker context.
type State struct {
	Active map[string]*Active `json:"active"`
}

// key maps a docker context to its state key ("" is the current context).
func key(ctx string) string {
	if ctx == "" {
		return "@current"
	}
	return ctx
}

// Store reads and writes the state file.
type Store struct{ Path string }

// Load returns the state; a missing file is an empty state.
func (s Store) Load() (State, error) {
	st := State{Active: map[string]*Active{}}
	data, err := os.ReadFile(s.Path)
	if errors.Is(err, fs.ErrNotExist) {
		return st, nil
	}
	if err != nil {
		return st, err
	}
	if err := json.Unmarshal(data, &st); err != nil {
		return st, fmt.Errorf("%s is corrupt (%w); remove it and run `mira lab stop`", s.Path, err)
	}
	if st.Active == nil {
		st.Active = map[string]*Active{}
	}
	for _, a := range st.Active {
		if a == nil {
			continue
		}
		for id, n := range a.Hints {
			if n < 0 {
				a.Hints[id] = 0
			}
		}
	}
	return st, nil
}

// Save writes the state atomically (temp file in the same directory, then rename).
func (s Store) Save(st State) error {
	data, err := json.MarshalIndent(st, "", "  ")
	if err != nil {
		return err
	}
	dir := filepath.Dir(s.Path)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	tmp, err := os.CreateTemp(dir, ".state-*.tmp")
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
	return os.Rename(tmp.Name(), s.Path)
}

// setResults records the last result of each check in rs.
func (a *Active) setResults(rs []Result, now time.Time) {
	if a.Results == nil {
		a.Results = map[string]CheckRecord{}
	}
	for _, r := range rs {
		if r.Errored {
			continue // could not run (exec failure): not a verdict on the lab, keep the earlier result
		}
		a.Results[r.ID] = CheckRecord{Pass: r.Pass, Reason: r.Reason, Time: now.UTC()}
	}
}

// recordResults stores rs under the lab named name: it re-reads the state under the lock so a concurrent writer
// (the panel and the CLI, or a hint) is not overwritten, and skips silently if that lab is gone or was reset since
// the run began (started identifies the instance).
func (e *Engine) recordResults(ctx context.Context, name string, started time.Time, rs []Result) error {
	unlock, err := e.lock(ctx)
	if err != nil {
		return err
	}
	defer unlock()
	st, err := e.Store.Load()
	if err != nil {
		return err
	}
	a := st.Active[key(e.Context)]
	if a == nil || a.Name != name || !a.Started.Equal(started) {
		return nil // gone, or reset/restarted since the checks began: they ran against the old instance
	}
	a.setResults(rs, e.Now())
	return e.Store.Save(st)
}
