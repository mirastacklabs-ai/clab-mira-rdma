# Handoff

Last updated 2026-11-30. Start here when resuming. `main` holds all work; the workspace is clean.

## Status

- Target: **v1.0, full scope, about 3.5–4 months** (solo + Claude Code subagents). v0.x are internal milestones.
  See [plan.md](plan.md) §8 and §14 (decisions D1–D18).
- **P0 Foundations: complete, including its follow-ups.**
  - Lab VMs on the Mac: `mira` (arm64, native) and `mira-amd64` (x86_64, QEMU), both on pinned mainline 7.3.6.
  - `make smoke-all` passes on both (rxe and siw between two containers).
  - The pre-push hook gates lab-affecting pushes.
- **Images are published and signed:** `ghcr.io/mirastacklabs-ai/mira-host` and `docker.io/mirastack/mira-host`.
  - `:edge` + `:sha-<short>` on `main`, and versioned on `vX.Y.Z` tags.
  - Multi-arch (amd64 + arm64), with SBOM and provenance attestations.
  - cosign keyless signatures, verified on both registries. Verifying needs **cosign v3+**.
  - The base image is Ubuntu 26.04 (rdma-core 61, perftest 25.01, UCX 1.20).

## Next, in order

1. **P1 MVP:** a lossy fabric (plain Linux router), the lab engine (`mira lab start|check|hint|reset|solution`), and
   labs M0–M1. Ends with the v0.1 internal milestone. Plan first, as Opus, and ask the open questions in one round.
2. **Kernel 7.4.y bump (D17), when stable ships.** On 2026-11-30 mainline was at 7.4-rc5.
   - It carries rxe fix 4af07308d822 and enables IPv6 RoCE.
   - Update the pins and SHA-256 in `vm/colima/mira-vm.sh` for both arches, then `up` (GRUB one-shot boot with
     rollback) and `smoke-all`.
3. **Close-out, after all planned tasks (plan §8): diagrams refresh.** Regenerate everything in `docs/diagrams/` (see
   its README) against the as-built system. Drop the "(planned)" labels, use measured metrics, and add new labs.

## Known limitations and gotchas

- **Containerlab node restarts:** `docker restart` of a lab node recreates its netns, so its links and rxe device are
  lost. Redeploy the lab instead (`containerlab deploy --reconfigure`).
- **Docker Hub token:** it's an **organization access token**, so `DOCKERHUB_USERNAME` is `mirastack`. It needs
  push on `mirastack/*` and "Public repositories: read-only". The pre-created repos are `mira-host`,
  `mira-switch`, `mira-ibsim` and `mira-ns3`.
- **Publish workflow:** the build jobs push to GHCR only. The merge job signs, then copies to Docker Hub. A Docker
  Hub failure leaves GHCR published and signed, then fails the run.
- **Mac host:**
  - The shell is zsh: it doesn't word-split `$VAR`, and there's no `timeout`. Use bash heredocs for scripts.
  - Approved host installs: `qemu`, `lima-additional-guestagents`, `node`, `ffmpeg`, `poppler`, `mupdf-tools`.
- **Docker context:** `colima start/restart` flips it. Restore it with `docker context use colima`.
- **Mirror outages:** if `archive.ubuntu.com` is unreachable, validate image changes through mirrors
  (`ports.ubuntu.com` for arm64, `mirror.us.leaseweb.net` for amd64) with a temporary Dockerfile; see git history.

## Environment (verify on resume)

```sh
git pull && git status -sb                                             # main, clean
vm/colima/mira-vm.sh up && MIRA_ARCH=x86_64 vm/colima/mira-vm.sh up   # lab VMs are stopped when idle
docker context show                                                    # colima
make DOCKER="docker --context colima" lint go-test go-build docs-build
make smoke-all                                                         # both arches PASS (~5 min)
```

## Working rules

See CLAUDE.md:

- **Golden rules:** orchestrator health checks, escalation, preflight, waiter discipline, open questions as
  options, clean workspace.
- **Containers only:** with the approved host exceptions listed above.
- **Sign-off:** every commit uses `git commit -s`.
