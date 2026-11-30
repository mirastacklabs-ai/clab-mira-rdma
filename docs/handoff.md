# Handoff: P0 Foundations

Last updated 2026-11-30 (paused: user travelling). Start here when resuming.

## Status

- Target: **v1.0, full scope, about 3.5–4 months** (solo + Claude Code subagents); v0.x are internal milestones. See [plan.md](plan.md) §8 and §14.
- **P0 on macOS: done.** `make smoke-p0` runs two `mira-host` containers under Containerlab in the Colima `mira` VM:
  - rxe: about 1.3 GB/s, about 3–7 us
  - siw: about 3.2 GB/s, about 2.6–4.5 us
- **P0 on Linux: done (2026-11-30).** `make smoke-all` passes on Linux arm64 (`mira`, native) and amd64
  (`mira-amd64`, QEMU-emulated) kernels, both pinned to 7.3.6 (plan D8–D12). **P0 is complete.**

## What exists

| Area | Path | Notes |
|---|---|---|
| Plan v0.2 | `docs/plan.md` | Decisions D1–D7, kernel strategy (§6), risks (§12) |
| Findings | `docs/findings/p0-rdma-on-colima.md` | Results on 6.8, 7.0 and 7.3.6, rxe root cause, install gotchas |
| macOS lab VM | `vm/colima/mira-vm.sh` | `up` (idempotent, also repairs), `status`, `down`, `ssh`. Pinned mainline 7.3.6, SHA-256 verified |
| Host image | `images/mira-host/` | rxe/siw device per node (`<type>-<hostname>`), mknod, waits for netdev |
| Smoke lab | `labs/p0-smoke/` | `make smoke-p0`: deploy, then `ib_write_bw` + `ib_send_lat` over rxe and siw, then destroy |
| Both-arch gate | `make smoke-all`, `.githooks/pre-push` | Runs the smoke lab on every existing lab VM; the hook (`make hooks`) runs it on lab-affecting pushes |
| CLI | `cli/` | `mira doctor` (kernel, modules, rxe netns, AF_XDP, eBPF, tools, resources), `mira version` |
| Tooling | `Makefile`, `.github/` | Everything runs in containers. CI: amd64 + arm64, darwin vet/build |

## Next, in order

0. **PR #1 (ubuntu:26.04 base): validated 2026-11-30.**
   - `smoke-all` passes on both arches with the 26.04 image: arm64 rxe 1440 MB/s, siw 4437 MB/s.
   - Versions: rdma-core 61.0, perftest 25.01, UCX 1.20, Open MPI 5.0.10.
   - The build used reachable mirrors (`ports.ubuntu.com` for arm64, `mirror.us.leaseweb.net` for amd64), because
     this network couldn't reach `archive.ubuntu.com` or `security.ubuntu.com`.
   - The stale Dockerfile comment is fixed. That push re-ran `smoke-all` against the official Ubuntu archive.
1. **Follow-ups found in P0:**
   - **Done (2026-11-30):**
     - Lab-scoped device names: `<type>-<lab>-<node>-<hash6>` from Containerlab's `CLAB_LABEL_*` vars, so labs can't
       collide. Two labs ran side by side.
     - Idempotent init: an existing device on the same netdev is reused.
     - GRUB one-shot boot with rollback in `mira-vm.sh` (the 6.8 to 7.3.6 round trip was tested).
     - CI image build, sign and publish to GHCR and Docker Hub (PR #2).
   - **Containerlab limitation:** `docker restart` of a lab node recreates its netns, so its links and rxe device are
     lost and it can't recover. Redeploy the lab instead: `containerlab deploy --reconfigure`.
   - **Open:**
     - **Kernel pin:** bump to 7.4.y stable when it ships (D17; mainline was at 7.4-rc5).
     - **Docker Hub publish:** confirm it on `main`. The org access token's username is `mirastack`.
     - **CI fix:** merge the Docker Hub failure fix, so a Docker Hub failure no longer blocks GHCR.
2. **P1 MVP:** lossy fabric (plain Linux router), lab engine (`mira lab ...`), modules M0–M1.
3. **Close-out, after all planned tasks (plan §8): diagrams refresh.** Regenerate every diagram in
   `docs/diagrams/` (see its README for the commands) to match the as-built system. Drop the "(planned)" labels,
   use measured metrics, and add diagrams for new labs.

## Environment (verify on resume)

```sh
vm/colima/mira-vm.sh up && MIRA_ARCH=x86_64 vm/colima/mira-vm.sh up   # lab VMs are stopped when idle
docker context show                      # expect: colima
colima list                              # default (untouched), mira (arm64), mira-amd64 (x86_64, QEMU)
vm/colima/mira-vm.sh status              # expect kernel 7.3.6, modules loaded, pin OK
make smoke-all                           # both arches; expect aarch64 PASS, x86_64 PASS (~5 min)
```

## Working rules

- See CLAUDE.md, including the golden rule (orchestrator checks any subagent running over 10 minutes) and
  escalation (Sonnet fails the same bug twice, then Opus fixes it).
- Never touch the Colima `default` profile.
- `colima start/restart` flips the docker context.
