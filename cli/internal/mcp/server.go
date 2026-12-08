// SPDX-License-Identifier: Apache-2.0

// Package mcp is the Model Context Protocol tutor server: the learner's AI harness teaches the course through it.
// Everything that touches a lab goes through a Backend; nothing here runs on the host and nothing writes to stdout
// (stdout carries the protocol).
package mcp

import (
	"context"
	"embed"
	"io/fs"
	"strings"

	"github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/course"
	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/lab"
)

//go:embed teacher
var teacherFS embed.FS

// Backend is what the tutor needs from the lab engine. Methods that run an operation return the operation's
// output text; while they run they may report progress lines with ReportProgress(ctx, line).
type Backend interface {
	StatusDoc() (*lab.StatusDoc, error)
	Nodes() ([]string, error) // node names of the active lab's topology
	Course() (course.Map, error)
	Check(ctx context.Context, task string) (string, error)
	// HintText reveals the next hint of a check, or with all every hint of it (all recorded as revealed).
	HintText(ctx context.Context, check string, all bool) (string, error)
	// LabInfo returns a lab's README (readme), tasks and checks (tasks), teacher notes (teacher) or its
	// real-vs-modelled section.
	LabInfo(id, part string) (string, error)
	// Exec runs a read-only command (already parsed) on a node of the active lab.
	Exec(ctx context.Context, node string, argv []string) (out string, exit int, err error)
	Apply(ctx context.Context, node, cmd, task string) (out string, exit int, err error)
	DemoFix(ctx context.Context, task string) (string, error)
	Start(ctx context.Context, labID, name string) (string, error)
	Resume(ctx context.Context, labID string) (string, error)
	RedoTask(ctx context.Context, task string) (string, error)
	Reset(ctx context.Context) (string, error)
	Stop(ctx context.Context) (string, error)
	GrafanaURL() (string, error) // "" when the active lab has no telemetry
}

type progressKey struct{}

// WithProgress returns a context whose ReportProgress calls go to fn.
func WithProgress(ctx context.Context, fn func(line string)) context.Context {
	return context.WithValue(ctx, progressKey{}, fn)
}

// ReportProgress sends one line of progress for the running tool call (a no-op when the caller sent no progress
// token).
func ReportProgress(ctx context.Context, line string) {
	if fn, ok := ctx.Value(progressKey{}).(func(string)); ok && fn != nil {
		fn(line)
	}
}

type tutor struct {
	b Backend
}

// NewServer builds the tutor server around b.
func NewServer(b Backend, version string) *mcp.Server {
	s := mcp.NewServer(&mcp.Implementation{Name: "mira", Title: "Mira RDMA tutor", Version: version},
		&mcp.ServerOptions{Instructions: instructions()})
	t := &tutor{b: b}
	t.addTools(s)
	t.addResources(s)
	t.addPrompts(s)
	return s
}

func teacherFile(name string) string {
	data, err := fs.ReadFile(teacherFS, "teacher/"+name)
	if err != nil {
		panic("mcp: embedded teacher file missing: " + name) // a build error, caught by the tests
	}
	return strings.TrimSpace(string(data))
}

func instructions() string { return teacherFile("instructions.md") }
