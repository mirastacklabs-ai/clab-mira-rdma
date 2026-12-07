// SPDX-License-Identifier: Apache-2.0

package telemetry

import (
	"bytes"
	"encoding/json"
	"strconv"
	"strings"
)

// WithPortSpeed returns the dashboard JSON with the value of its `speed_mbps` constant variable (and the
// "1000 Mb/s sim = 400G" scale text in titles) replaced by the lab's simulated port speed in Mb/s (D5, D26). An empty
// or default (1000) speed, a dashboard without that variable, or invalid JSON returns the input unchanged. The
// committed dashboard defaults are never edited, only the written copy.
func WithPortSpeed(dash []byte, speed string) []byte {
	n, err := strconv.Atoi(speed)
	if speed == "" || speed == "1000" || err != nil || n <= 0 {
		return dash
	}
	var doc map[string]any
	if json.Unmarshal(dash, &doc) != nil {
		return dash
	}
	tpl, _ := doc["templating"].(map[string]any)
	list, _ := tpl["list"].([]any)
	found := false
	for _, v := range list {
		m, _ := v.(map[string]any)
		if m == nil || m["name"] != "speed_mbps" {
			continue
		}
		found = true
		m["query"] = speed
		if cur, ok := m["current"].(map[string]any); ok {
			cur["text"], cur["value"] = speed, speed
		}
		if opts, ok := m["options"].([]any); ok {
			for _, o := range opts {
				if om, ok := o.(map[string]any); ok {
					om["text"], om["value"] = speed, speed
				}
			}
		}
	}
	if !found {
		return dash
	}
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	enc.SetIndent("", "  ")
	if enc.Encode(doc) != nil {
		return dash
	}
	out := bytes.TrimRight(buf.Bytes(), "\n")
	scale := strconv.FormatFloat(float64(n)*0.4, 'f', -1, 64) + "G"
	return []byte(strings.ReplaceAll(string(out), "1000 Mb/s sim = 400G", speed+" Mb/s sim = "+scale) + "\n")
}
