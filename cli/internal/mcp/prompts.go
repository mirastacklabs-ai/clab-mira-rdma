// SPDX-License-Identifier: Apache-2.0

package mcp

import (
	"context"
	"fmt"
	"strings"

	"github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/mirastacklabs-ai/clab-mira-rdma/cli/internal/lab"
)

func (t *tutor) addPrompts(s *mcp.Server) {
	add := func(name, title, desc string, args []*mcp.PromptArgument) {
		s.AddPrompt(&mcp.Prompt{Name: name, Title: title, Description: desc, Arguments: args},
			func(_ context.Context, req *mcp.GetPromptRequest) (*mcp.GetPromptResult, error) {
				body := teacherFile("prompts/" + name + ".md")
				extra := ""
				if v := strings.TrimSpace(req.Params.Arguments["target"]); v != "" {
					extra = ": " + v
				}
				body = strings.ReplaceAll(body, "{{args}}", extra)
				body = strings.ReplaceAll(body, "{{context}}", t.contextText())
				return &mcp.GetPromptResult{Description: desc, Messages: []*mcp.PromptMessage{
					{Role: "user", Content: &mcp.TextContent{Text: body}}}}, nil
			})
	}
	add("start", "Start or resume my course", "Orient me and start or resume the course.", nil)
	add("stuck", "I'm stuck", "Help me with the failing check.", nil)
	add("explain", "Explain what I'm seeing", "Explain a node, command output or counter.",
		[]*mcp.PromptArgument{{Name: "target", Description: "the node, counter or output to explain"}})
	add("quiz", "Quiz me", "Check my understanding of the current task's concepts.", nil)
}

// contextText summarises the course and the running lab for a prompt. It never fails: a missing piece is said so.
func (t *tutor) contextText() string {
	var b strings.Builder
	if m, err := t.b.Course(); err == nil {
		fmt.Fprintf(&b, "Course: %d of %d labs done; %d hints used; %d assisted checks.\n", m.Done, m.Total, m.Hints, m.Assisted)
	}
	d, err := t.b.StatusDoc()
	if err != nil {
		b.WriteString("No lab is running.\n")
		return strings.TrimSpace(b.String())
	}
	fmt.Fprintf(&b, "Active lab: %s (%s).\n", d.Lab, d.Title)
	if d.CurrentTask == "" {
		b.WriteString("All checks of this lab pass.\n")
	} else {
		fmt.Fprintf(&b, "Current task: %s.\n", d.CurrentTask)
	}
	first := true
	for _, task := range d.Tasks {
		if task.ID != d.CurrentTask {
			continue
		}
		for _, c := range task.Checks {
			fmt.Fprintf(&b, "- check %s [%s]: %s (hints %d/%d)", c.ID, c.Result, c.Desc, c.Hints, c.HintsTotal)
			if c.Reason != "" && c.Result != lab.ResultPass {
				fmt.Fprintf(&b, " reason: %s", c.Reason)
			}
			b.WriteString("\n")
			if c.Result != lab.ResultPass && first {
				first = false
				fmt.Fprintf(&b, "  ^ first failing check: %s\n", c.ID)
			}
		}
	}
	return strings.TrimSpace(b.String())
}
