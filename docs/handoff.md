# Handoff: P0 Foundations

Last updated 2026-11-30. Start here when resuming.

## Status

- Target: **v1.0, full scope, about 3.5–4 months** (solo + Claude Code subagents); v0.x are internal milestones. See [plan.md](plan.md) §8 and §14.
- **P0 on macOS: done.** `make smoke-p0` runs two `mira-host` containers under Containerlab in the Colima `mira` VM:
  - rxe: about 1.3 GB/s, about 3–7 us
  - siw: about 3.2 GB/s, about 2.6–4.5 us
- **P0 on Linux: open.** This is the last P0 exit criterion.

## What exists

| Area | Path | Notes |
|---|---|---|
| Plan v0.2 | `docs/plan.md` | Decisions D1–D7, kernel strategy (§6), risks (§12) |
| Findings | `docs/findings/p0-rdma-on-colima.md` | Results on 6.8, 7.0 and 7.3.6, rxe root cause, install gotchas |
| macOS lab VM | `vm/colima/mira-vm.sh` | `up` (idempotent, also repairs), `status`, `down`, `ssh`. Pinned mainline 7.3.6, SHA-256 verified |
| Host image | `images/mira-host/` | rxe/siw device per node (`<type>-<hostname>`), mknod, waits for netdev |
| Smoke lab | `labs/p0-smoke/` | `make smoke-p0`: deploy, then `ib_write_bw` + `ib_send_lat` over rxe and siw, then destroy |
| CLI | `cli/` | `mira doctor` (kernel, modules, rxe netns, AF_XDP, eBPF, tools, resources), `mira version` |
| Tooling | `Makefile`, `.github/` | Everything runs in containers. CI: amd64 + arm64, darwin vet/build |

## Next, in order

1. **Linux validation (P0 exit).** GitHub-hosted runners have kernels below 7.1, so rxe can't run there. Choose one:
   - a self-hosted runner with a >= 7.1 kernel;
   - a nested VM in CI with the pinned kernel;
   - siw-only on hosted runners plus rxe on self-hosted.

   Then run `make smoke-p0` on Linux amd64 and arm64.
2. **Follow-ups found in P0:**
   - **Device names.** `mira-host-init` should include the lab name in device names, so two labs with the same node names can run at once. Use containerlab's `CLAB_LABEL_*` env vars.
   - **Kernel pin.** Bump to 7.4.y stable when it ships (fix 4af07308d822; enables IPv6 RoCE).
   - **CI image build.** Add `image-mira-host` to CI (multi-arch buildx), and publish to GHCR with cosign later (plan §10).
3. **P1 MVP:** lossy fabric (plain Linux router), lab engine (`mira lab ...`), modules M0–M1.

## Environment (verify on resume)

```sh
docker context show                      # expect: colima
colima list                              # default (untouched) + mira (8 CPU/16 GiB/60 GiB)
vm/colima/mira-vm.sh status              # expect kernel 7.3.6, modules loaded, pin OK
make DOCKER="docker --context colima-mira" image-mira-host && make smoke-p0   # expect PASS
```

## Working rules

- See CLAUDE.md, including the golden rule (orchestrator checks any subagent running over 10 minutes) and
  escalation (Sonnet fails the same bug twice, then Opus fixes it).
- Never touch the Colima `default` profile.
- `colima start/restart` flips the docker context.
