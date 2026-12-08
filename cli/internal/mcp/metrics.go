// SPDX-License-Identifier: Apache-2.0

package mcp

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"time"
)

const (
	metricsTimeout  = 15 * time.Second
	maxMetricsBytes = 256 << 10
	// datasourceProxy is Grafana's proxy to the lab's VictoriaMetrics (datasource uid mira-vm, readable as the
	// anonymous Viewer the lab's Grafana runs with).
	datasourceProxy = "/api/datasources/proxy/uid/mira-vm/api/v1/"
)

var now = time.Now

// metricsClient never follows redirects: the proxy answers directly, and a redirect could point off the loopback.
var metricsClient = &http.Client{
	Timeout:       metricsTimeout,
	CheckRedirect: func(*http.Request, []*http.Request) error { return http.ErrUseLastResponse },
}

// queryMetrics runs a PromQL query through the lab's Grafana datasource proxy.
func (t *tutor) queryMetrics(ctx context.Context, in metricsInput) (string, error) {
	if strings.TrimSpace(in.Query) == "" {
		return "", errors.New("query is empty")
	}
	base, err := t.b.GrafanaURL()
	if err != nil {
		return "", fail(err)
	}
	if base == "" {
		return "", errors.New("telemetry is off for this lab (started with --no-telemetry)")
	}
	q := url.Values{"query": {in.Query}}
	endpoint := "query"
	if in.Range != "" {
		d, err := time.ParseDuration(in.Range)
		if err != nil || d <= 0 {
			return "", fmt.Errorf("range %q is not a duration like 5m or 1h", in.Range)
		}
		end := now()
		step := max(d/60, 5*time.Second)
		q.Set("start", strconv.FormatInt(end.Add(-d).Unix(), 10))
		q.Set("end", strconv.FormatInt(end.Unix(), 10))
		q.Set("step", strconv.Itoa(int(step.Seconds()))+"s")
		endpoint = "query_range"
	}
	rctx, cancel := context.WithTimeout(ctx, metricsTimeout)
	defer cancel()
	req, err := http.NewRequestWithContext(rctx, http.MethodGet, strings.TrimRight(base, "/")+datasourceProxy+endpoint+"?"+q.Encode(), nil)
	if err != nil {
		return "", err
	}
	resp, err := metricsClient.Do(req)
	if err != nil {
		return "", fmt.Errorf("telemetry query failed: %w", err)
	}
	defer func() { _ = resp.Body.Close() }()
	body, err := io.ReadAll(io.LimitReader(resp.Body, maxMetricsBytes))
	if err != nil {
		return "", err
	}
	if resp.StatusCode != http.StatusOK {
		return "", fmt.Errorf("telemetry query failed: %s: %s", resp.Status, strings.TrimSpace(string(body)))
	}
	return string(body), nil
}
