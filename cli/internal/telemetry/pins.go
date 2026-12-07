// SPDX-License-Identifier: Apache-2.0

package telemetry

// Image pins for the telemetry nodes (plan D70): multi-arch index digests, pulled from Docker Hub, never rebuilt.
// Bumps follow the base-image rule in CLAUDE.md (smoke-all and obs-it must pass before merging).
const (
	// VMImage is victoriametrics/victoria-metrics:v1.157.0.
	VMImage = "victoriametrics/victoria-metrics@sha256:322a7a92fdcc269280e9c38af94c83bc76827a31b792acbc60e44394e7f29c20"
	// GrafanaImage is grafana/grafana:13.3.2.
	GrafanaImage = "grafana/grafana@sha256:81556409ba48b2b922e0adb69a2511337d8ba7578f11962eefa6149a2d815101"
)
