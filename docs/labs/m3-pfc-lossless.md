---
title: "M3: Lossless RoCE with PFC"
---

--8<-- "labs/m3-pfc-lossless/README.md"

## See it live

Open the **Topology** dashboard (see [Telemetry and dashboards](../gui/grafana.md)) during the incast tasks: the P badge
on the sender ports shows PFC pause in task 2 and the headroom effect in task 3. **Lossless Health** has the XOFF/XON
counts per priority and the headroom and watermark panels. `mira lab panel` shows the overlay next to the task checks.
