// SPDX-License-Identifier: Apache-2.0

package mcp

import (
	"context"
	"encoding/json"
	"regexp"

	"github.com/modelcontextprotocol/go-sdk/mcp"
)

var labResourceRe = regexp.MustCompile(`^mira://lab/([^/]+)/(readme|tasks|teacher|real-vs-modelled)$`)

var labParts = []struct{ part, desc string }{
	{"readme", "the lab README (the task sheet)"},
	{"tasks", "the lab's tasks and checks"},
	{"teacher", "teacher notes: concepts, Socratic questions, misconceptions"},
	{"real-vs-modelled", "what the lab runs for real and what the simulation models"},
}

func (t *tutor) addResources(s *mcp.Server) {
	s.AddResource(&mcp.Resource{URI: "mira://course", Name: "course", MIMEType: "application/json",
		Description: "The course map with the learner's progress."},
		func(_ context.Context, req *mcp.ReadResourceRequest) (*mcp.ReadResourceResult, error) {
			m, err := t.b.Course()
			if err != nil {
				return nil, fail(err)
			}
			b, err := json.MarshalIndent(m, "", "  ")
			if err != nil {
				return nil, err
			}
			return resourceText(req.Params.URI, "application/json", string(b)), nil
		})
	for _, p := range labParts {
		s.AddResourceTemplate(&mcp.ResourceTemplate{URITemplate: "mira://lab/{id}/" + p.part, Name: "lab-" + p.part,
			MIMEType: "text/markdown", Description: "A lab's " + p.desc + "."},
			func(_ context.Context, req *mcp.ReadResourceRequest) (*mcp.ReadResourceResult, error) {
				m := labResourceRe.FindStringSubmatch(req.Params.URI)
				if m == nil {
					return nil, mcp.ResourceNotFoundError(req.Params.URI)
				}
				out, err := t.b.LabInfo(m[1], m[2])
				if err != nil {
					return nil, err
				}
				return resourceText(req.Params.URI, "text/markdown", out), nil
			})
	}
}

func resourceText(uri, mime, text string) *mcp.ReadResourceResult {
	return &mcp.ReadResourceResult{Contents: []*mcp.ResourceContents{{URI: uri, MIMEType: mime, Text: text}}}
}
