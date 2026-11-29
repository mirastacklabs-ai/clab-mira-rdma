# Handoff: P0 Foundations (paused 2026-11-29 ~14:35 PST)

The Mac went offline mid-P0. Resume from this page.

## Where we are

- Branch `p0-foundations`, pushed to `origin`. Plan v0.2: [plan.md](plan.md). Decisions D1–D7: plan §14.
- Target: **v1.0, full scope, about 3.5–4 months** (solo + Claude Code subagents). v0.x are internal milestones.

**Done in this branch:**

- Plan v0.2: decisions recorded and estimates rewritten for agent pace.
- Project `CLAUDE.md`, with the golden rule that the main session orchestrates and checks any subagent running over 10 minutes.
- Repo scaffolding:
  - `Makefile`: every tool runs in a container; `make help` lists the targets.
  - GitHub Actions CI on amd64 and arm64, mkdocs, README, CONTRIBUTING (DCO), CoC, SECURITY, templates, dependabot.
- `mira doctor` + `mira version` (Go, `cli/`). `make lint go-test go-build go-vet-darwin` pass.
- QA review: 0 P0/P1. Five scaffolding fixes are applied. Three doctor fixes are still open (below).
- Finding: [findings/p0-rdma-on-colima.md](findings/p0-rdma-on-colima.md). **rxe fails between containers on 6.8 and 7.0. siw works.** Root cause confirmed in source: rxe hardcodes `init_net` in 7.0. Upstream netns support landed in **7.1**: commits 13f2a53c2a71 and f1327abd6abe, plus the nldev dellink hook. Later fixes include 4af07308d822.

## Kernel question: resolved

The mainline **7.3.6** test passed: rxe carries traffic between containers, with no leaks across lifecycle cycles. siw
still works. See the update in [findings/p0-rdma-on-colima.md](findings/p0-rdma-on-colima.md). Decision: pin 7.3.6 (IPv4
RoCE only) and move to 7.4.y stable when it ships, for fix 4af07308d822.

## Next, in order

1. **`mira doctor` fixes** (one Sonnet task, all in `cli/internal/doctor/checks.go`):
   - Set `rxeNetnsSymbols` to `rxe_ns_init` and `rxe_ns_pernet_sk4`. They're only visible after `modprobe rdma_rxe`.
   - For rxe: WARN below 7.1, saying siw labs only, with the fix "use the mira VM kernel".
   - QA Q01: a built-in module is PASS "built-in", not a modprobe hint.
   - QA Q03: surface the gzip and uname errors in the ebpf WARN detail.
   - QA Q05: note that the memory check reads the VM's RAM, not cgroup limits.
2. **macOS setup script** in `vm/colima/`, replacing the UTM/Parallels image in plan §6. It must:
   - create the `mira` profile (`--vm-type vz --cpu 8 --memory 16 --disk 60`);
   - install the pinned mainline kernel (7.3.6 debs; handle the failing postinst trigger) and restart the VM;
   - `modprobe rdma_rxe siw rdma_ucm`;
   - restore the docker context;
   - run `mira doctor`.

   Then update plan §6 and §12 and P0's scope in §8.
3. **`mira-host` image** (`images/mira-host/`). Init must:
   - create rxe/siw devices with globally unique names (`<type>-<node>`);
   - mknod `/dev/infiniband/uverbs*` and `rdma_cm` after device creation;
   - default perftest/rping to bound source IPs.
4. **Linux validation** (P0 exit criterion). Open question: a GitHub-hosted runner's kernel is below 7.1. Use a self-hosted runner or a VM-based CI runner with the pinned kernel.
5. **P0 exit:** two containers run `ib_write_bw` over rxe and over siw on the M-series VM and on Linux. Then P1.

## Environment state (verify on resume)

```sh
docker context show          # expect: colima (any mira start/restart flips it)
colima list                  # default: 2 CPU/2 GiB, untouched. mira: 8 CPU/16 GiB/60 GiB
colima ssh -p mira -- uname -r                         # expect 7.3.6-070306-generic
docker --context colima-mira rmi rxetest              # optional: test image left by the kernel agent
docker --context colima-mira ps -a                     # expect empty; remove leftover test containers
colima ssh -p mira -- rdma link                        # expect empty
make DOCKER="docker --context colima" lint go-test go-build   # expect all pass
```

- Docker volumes on `colima`: `mira-go`, `mira-gomod`, `mira-gobuild` (the last two from the doctor agent, now unused; safe to remove).
- Images pinned in the `Makefile` that haven't been pulled yet: rust, hadolint, shellcheck.

## Orchestration rules to keep

- Sonnet implements, research uses research-agent, review uses qa-reviewer (read-only).
- Check any agent running over 10 minutes.
- Use ONE waiter per job, and it must exit on failure.
- Never touch the Colima `default` profile.
- Install nothing on the Mac host.
- Stage files by name and commit with `git commit -s`.
