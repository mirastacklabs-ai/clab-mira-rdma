# P5 spike (T1): Canvas connections, Lima forwarding, image pins

Date 2026-12-07, arm64 lab VM `colima-mira`, lab M3 with 2 senders into h3 (`ib_write_bw`, util on `Ethernet8` about 96%).
VictoriaMetrics and Grafana were run by hand on the lab's `clab` network (alias `vm` for VictoriaMetrics).

## 1. Canvas: field-driven connection colour and width = YES (Grafana 13.3.2)

Provisioned JSON loads (`/api/dashboards/uid/spike` 200), `/api/ds/query` returns the series, and the rendered panel shows a
red, thick arrow leaf1 to h3 at 96% util (screenshot via a browser on the Mac, through the Lima forward).

Shape the generator must emit (panel `type: canvas`):

- Query: one frame, `legendFormat` is the field name the connection binds to (here `util`):
  `{"refId":"A","datasource":{"type":"prometheus","uid":"mira-vm"},"expr":"100 * rate(mira_port_tx_bytes_total{port=\"Ethernet8\"}[10s]) * 8 / 1e9","legendFormat":"util","range":true}`
- Thresholds are plain `fieldConfig.defaults` (they colour the connection from the bound field):
  `"unit":"percent","min":0,"max":100,"color":{"mode":"thresholds"},"thresholds":{"mode":"absolute","steps":[{"color":"green","value":null},{"color":"orange","value":50},{"color":"red","value":90}]}`
- Elements: `options.root = {"type":"frame","name":"Element 1","background":{"color":{"fixed":"transparent"}},"border":{"color":{"fixed":"transparent"}},"constraint":{"horizontal":"left","vertical":"top"},"elements":[...]}`
- One element (pixel `placement`, no `placement` units other than px):
  `{"type":"rectangle","name":"leaf1","config":{"text":{"mode":"fixed","fixed":"leaf1"},"align":"center","valign":"middle","color":{"fixed":"#ffffff"},"size":14},"background":{"color":{"fixed":"#2b6cb0"}},"border":{"color":{"fixed":"#ffffff"},"width":1},"constraint":{"horizontal":"left","vertical":"top"},"placement":{"left":50,"top":100,"width":120,"height":60},"connections":[...]}`
- Connection (lives on the SOURCE element; `targetName` is the target element `name`; x/y are -1..1 relative to the element
  box, source x:1,y:0 and target x:-1,y:0 were what I used and both anchors landed on the element edges):
  `{"source":{"x":1,"y":0},"target":{"x":-1,"y":0},"targetName":"h3","path":"straight","color":{"field":"util","fixed":"#808080"},"size":{"field":"util","fixed":2,"min":6,"max":14}}`
- Colour comes from the thresholds of the bound field (`fixed` is the fallback with no data). Width maps the field linearly
  between the field `min`/`max` (0..100 here) onto `size.min..max`. The arrowhead grows with the width.
- Gotcha: with `size.min:1,max:12` the line rendered about 1 px at 96% on the first load; with `min:6,max:14` it was thick.
  Use `min >= 4` and check the rendering in T5 (not root-caused).
- One query frame per field: for many links, give each query its own `legendFormat` (`util_<link>`) and bind each connection
  to its field. Badges are separate text/rectangle elements whose `config.text` is `{"mode":"field","field":"<name>"}`
  (not exercised here; verify in T5).
- Not needed: the Node Graph fallback (D65). Not exercised, so its shape is not recorded.

## 2. Lima port forwarding: YES

Container started with `-p 127.0.0.1:13000:3000` in `colima-mira`; on the Mac `curl http://127.0.0.1:13000/api/health` returned
`{"database":"ok","version":"13.3.2",...}`. I did not test a `0.0.0.0` bind (Lima forwards 0.0.0.0 binds to the Mac's
all interfaces by default, so keep `127.0.0.1`, as D69 does).

## 3. Image pins (multi-arch index digests, `buildx imagetools inspect`)

- `victoriametrics/victoria-metrics:v1.157.0` = `sha256:322a7a92fdcc269280e9c38af94c83bc76827a31b792acbc60e44394e7f29c20`
  (amd64, arm64, arm/v7, ppc64le, 386)
- `grafana/grafana:13.3.2` = `sha256:81556409ba48b2b922e0adb69a2511337d8ba7578f11962eefa6149a2d815101` (amd64, arm64, arm/v7)

VictoriaMetrics flags confirmed on v1.157.0: `-promscrape.config=/etc/mira/scrape.yml -retentionPeriod=1d -httpListenAddr=:8428`
(logged as accepted; the 2 s target `clab-mira-m3-pfc-lossless-leaf1:9101` was scraped, series queryable through Grafana).

## Other notes for T3

- Grafana ran with `GF_AUTH_ANONYMOUS_ENABLED=true`, `GF_AUTH_ANONYMOUS_ORG_ROLE=Viewer`, `GF_AUTH_DISABLE_LOGIN_FORM=true`,
  `GF_SECURITY_ALLOW_EMBEDDING=true`, `GF_PATHS_PROVISIONING=<dir>`; a dashboards provider `options.path` pointing at the
  dashboard JSON dir; datasource `uid: mira-vm`, `access: proxy`, `url: http://vm:8428`. All worked on first start.
- Files must be in the VM, not on the Mac: the Mac scratch dir is not mounted into `colima-mira`. Bind mounts of Mac paths
  for `scrape.yml` and provisioning need a path under `$HOME` (what lab start already uses), or copy via a volume.
- A client `ib_write_bw` with a different `-D` than the server fails ("duration mismatch"); use equal `-D`.
- Switch metrics seen on `:9101`: `mira_port_{rx,tx}_{bytes,packets}_total`, `mira_port_drops_total`, `mira_queue_*`,
  label `port="Ethernet8"`.
