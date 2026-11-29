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

## In flight when the Mac went offline

**Mainline kernel rxe test.** A subagent was testing in the `mira` VM. The VM was already booted on
**`7.3.6-070306-generic`** (Ubuntu mainline build), with 7.0.0-44 kept as fallback. The rxe tests below hadn't
reported. On resume, treat the result as unknown and re-run only what's missing:

1. `ib_write_bw` (with `-R` and with `-x <gid>`), `ib_send_lat` and `rping` between two containers, plus two
   pairs at once.
2. Five create-and-delete cycles (`rdma link delete`), plus one cycle that removes the containers ungracefully.
   Then check `rdma link`, the 4791 sockets per netns, and dmesg for WARN/BUG/refcount messages.
3. A siw regression check, and whether `exclusive` netns mode now works.
4. The rxe netns symbol in `/proc/kallsyms` (`grep rxe_ns`), for the doctor check.

Append the results to the findings doc.

## Next, in order

1. **Close the kernel question.** Finish the test above. If rxe works on 7.3.x, pin that kernel for the mira VM. If it doesn't, decide between a DKMS backport and per-host microVMs.
2. **`mira doctor` fixes** (one Sonnet task, all in `cli/internal/doctor/checks.go`):
   - Set the real rxe netns kallsyms symbol in `rxeNetnsSymbols`.
   - For rxe: WARN below 7.1, saying siw labs only, with the fix "use the mira VM kernel".
   - QA Q01: a built-in module is PASS "built-in", not a modprobe hint.
   - QA Q03: surface the gzip and uname errors in the ebpf WARN detail.
   - QA Q05: note that the memory check reads the VM's RAM, not cgroup limits.
3. **macOS setup script** in `vm/colima/`, replacing the UTM/Parallels image in plan §6. It must:
   - create the `mira` profile (`--vm-type vz --cpu 8 --memory 16 --disk 60`);
   - install the pinned mainline kernel and restart the VM;
   - `modprobe rdma_rxe siw rdma_ucm`;
   - restore the docker context;
   - run `mira doctor`.

   Then update plan §6 and §12 and P0's scope in §8.
4. **`mira-host` image** (`images/mira-host/`). Init must:
   - create rxe/siw devices with globally unique names (`<type>-<node>`);
   - mknod `/dev/infiniband/uverbs*` and `rdma_cm` after device creation;
   - default perftest/rping to bound source IPs.
5. **Linux validation** (P0 exit criterion). Open question: a GitHub-hosted runner's kernel is below 7.1. Use a self-hosted runner or a VM-based CI runner with the pinned kernel.
6. **P0 exit:** two containers run `ib_write_bw` over rxe and over siw on the M-series VM and on Linux. Then P1.

## Environment state (verify on resume)

```sh
docker context show          # expect: colima (any mira start/restart flips it)
colima list                  # default: 2 CPU/2 GiB, untouched. mira: 8 CPU/16 GiB/60 GiB
colima ssh -p mira -- uname -r                         # expect 7.3.6-070306-generic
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
