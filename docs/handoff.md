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

0. **Validate the merged ubuntu:26.04 base image (PR #1, merged 2026-11-30 as 95c4b8b without a local lab run).**
   `main`'s `mira-host` now builds from `ubuntu:26.04`, which hasn't been tested:
   - GitHub CI doesn't build images or run labs.
   - The local `smoke-all` was blocked: `archive.ubuntu.com` and `security.ubuntu.com` were unreachable from this
     network (port-80 timeouts; `ports.ubuntu.com` worked).

   On resume:
   1. Check reachability: `curl -I http://archive.ubuntu.com/ubuntu/dists/resolute/InRelease`.
   2. Start both VMs, then run `make smoke-all`.
   3. If it passes, fix the stale `# ubuntu:24.04` comment above `FROM` in `images/mira-host/Dockerfile`.
   4. If the image build or the labs fail on 26.04 (package names, rdma-core, perftest, UCX), revert 95c4b8b,
      or fix the package list, before any other lab work. The pre-push hook would block lab pushes until then.
1. **Follow-ups found in P0:**
   - **Device names.** `mira-host-init` should include the lab name in device names, so two labs with the same node names can run at once. Use containerlab's `CLAB_LABEL_*` env vars.
   - **Kernel pin.** Bump to 7.4.y stable when it ships (fix 4af07308d822; enables IPv6 RoCE).
   - **GRUB rollback (review Q12).** Boot a new kernel once with `grub-reboot`, and make it the default only after
     `uname -r` matches. That gives rollback if a future pin fails to boot.
   - **CI image build.** Add `image-mira-host` to CI (multi-arch buildx), and publish to GHCR with cosign later (plan §10).
2. **P1 MVP:** lossy fabric (plain Linux router), lab engine (`mira lab ...`), modules M0–M1.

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
