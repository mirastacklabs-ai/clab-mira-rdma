# P8 spec: MCP tutor and course progress (bring-your-own-AI teacher)

Status: **draft 2026-12-08** on branch `p8-design`; decisions D85–D91 in [plan §14](../plan.md#14-decisions-decided-2026-11-29).
Exit criterion (plan §8): a learner using their own MCP-capable AI harness feels that a real teacher is guiding them
through a lab, and can pause the course and pick it up later where they stopped.

## 1. Intent

clab-mira-rdma teaches RoCEv2/PFC/ECN fabric design through hands-on labs. Self-study with hints works, but a human
teacher does more: they know where you are, ask the right question, tie a counter to a concept, show you how when you
ask, and remember where you stopped last week. P8 gives every learner that teacher **without the project shipping any
AI** (D85). The learner brings their own harness (Claude, Antigravity, VS Code, opencode, ...). `mira` supplies the
classroom: lab state, checks, hints, counters, metrics, teaching notes and a course record, all through MCP.

The tutor is also a headline feature for adoption (D90): the README and docs present it prominently, and honestly.

## 2. Goals, non-goals, anti-goals

### Goals

- `mira mcp`: an MCP server in the `mira` binary that makes any MCP-capable harness teach like a human (D86).
- A local course tracker: progress across all labs that survives `stop`, `reset` and upgrades; pause and resume,
  including mid-lab (D87).
- A visual curriculum map (sequence, status, progress) in the local panel, plus `mira course` on the CLI (D87).
- Teacher notes for every lab, M0–M10 (D89).
- The teacher may demonstrate on request; demonstrated work is recorded as assisted (D88).
- README and docs feature the tutor (D90).

### Non-goals

- No bundled model, API key, hosted service, account, sync or telemetry about the learner.
- No per-harness plugins or extensions: plain MCP only.
- No multi-learner profiles (one learner per `$MIRA_HOME`); no instructor server. `mira course export` is the hand-off.
- No new labs, no changes to what a lab checks (P8 adds task tags and teacher notes, not new curriculum).

### Anti-goals (failure even if it "works")

- The teacher does the lab for the learner: answers given before the learner has tried, fixes applied unasked.
- Progress records that lie: a demonstrated pass shown as the learner's own, or a resumed lab whose earlier tasks
  are not actually in place.
- Claiming fidelity the simulation doesn't have, or claiming harness support nobody has tested.
- The MCP server can touch anything outside the lab containers (the learner's host, the VM, other docker contexts).

## 3. Constraints

- Go, inside `cli/` (cobra); in-process calls into `cli/internal/lab` (engine, state, lock) and `labspec`.
  New dependency: the official Go MCP SDK (`github.com/modelcontextprotocol/go-sdk`), version pinned.
- `mira` runs on the learner's machine and reaches the lab VM via the docker context (`MIRA_DOCKER_CONTEXT`,
  `runner.ResolveContext`). The MCP server inherits this; it never shells out on the host except via the engine's
  existing docker/containerlab runners.
- Builds/tests in containers only (`make DOCKER="docker --context colima" ...`); install nothing on the host.
- Labs are gated by `mira lab verify` / `make smoke-all` on both VMs; GitHub runners can't run labs.
- SPDX headers, DCO sign-off, Apache-2.0 for all new code (no GPL parts in P8).
- One active lab per docker context (existing engine rule) still holds.

## 4. Approaches considered (D86)

1. **`mira mcp` in the Go binary (chosen).** stdio server, in-process engine: no extra runtime, same state, lock and
   hint counters as CLI and panel; ships in the existing release; one harness config entry.
2. Separate wrapper (Python/TS) over `mira ... --json`: fast to prototype, but a second runtime to install, much CLI
   output has no JSON, and it drifts from the engine.
3. Streamable HTTP inside `mira lab panel`: could show a live teacher-action log, but only while the panel runs and
   stdio is the more widely supported transport. Kept as a possible later `mira mcp --http`, not in P8.

## 5. Course progress (D87)

**Store.** `$MIRA_HOME/progress.json`, separate from `state.json` (which stays "what's running now"). One learner per
`$MIRA_HOME`, independent of docker context (switching VMs keeps progress). Written with the same file lock as state.
Schema (versioned, `"version": 1`):

- per lab id: `status` (`not_started | in_progress | done`), `started`, `last_active`, `time_active` (sum of
  start→stop intervals), `current_task`, `lab_digest` (hash of the lab's `lab.yaml` at last update);
- per check id: `passed` (first pass time), `by` (`learner | assisted | replayed`), `hints` (max revealed), `attempts`;
- per task: `done` when all its checks have passed; `assisted` if any check is `assisted`.

A lab is `done` when every check has passed. Upgrades: unknown lab/check ids in the file are kept but ignored; new
checks start unpassed; a changed `lab_digest` is shown as "lab updated since you worked on it", never silently reset.

**Writers.** The engine updates progress wherever it already records results (`recordResults`), on `start`, `reset`,
`stop` and on every hint reveal. CLI, panel and MCP all go through the engine, so they agree.

**Sequencing.** `lab.yaml` gets an optional `requires: [lab ids]`. Advisory only: the map shows "recommended first",
`lab start` prints a one-line note, nothing is blocked. Initial graph (builder may adjust with the teacher notes):
M0 → M1 → M2 → M3 → {M4, M5}; M5 → M6 → M7; M1 → M8; M0 → M9; {M4, M5, M6} → M10.

**Pause and resume.** Pause is `mira lab stop` (progress already saved; `current_task` = first task not done).
Resume is `mira course resume [lab]` (default: the most recent in-progress lab), also exposed in the panel and MCP:

1. start the lab fresh (normal `Start`, telemetry as before);
2. **fast-forward**: run the `solution` steps tagged with tasks before `current_task`, in order;
3. run those tasks' checks; each must pass. Checks the learner had already passed keep their `by`; any check that
   passes now but had not passed before is recorded `replayed` (never `learner`);
4. tell the learner where they are ("M3, task t3: size the headroom").

If a replayed check fails, resume stops with the lab running at that point and says which check failed.

Contract (builder check): resume restores an **equivalent** state built from the solution's config, not the learner's
own commands (no command journal). Work done in the unfinished `current_task` is lost; `mira lab stop` with a task in
progress says so in one line ("t3 is unfinished; resume restarts it from the beginning"), and so does the MCP
`stop_lab` result. After an upgrade, replay uses the current release's solution steps; if `current_task` no longer
exists, resume lands on the first task with an unpassed check (my call).

**Task tags.** Every `solution` step gets `task: <task id>` (labspec validation: required once any step has one; task
ids must exist; steps grouped in task order). A step needed by several tasks is tagged with the earliest one. Steps that produce evidence (traffic runs that write
`/root/results/*`) are tagged with the task whose checks read it, so replay reproduces the artifacts. All 11 labs are
migrated in P8 (resume depends on it); where a lab's steps aren't grouped by task, the builder reorders or splits
them, keeping `verify` green on both VMs. Budget this as its own work item (my call).
`mira lab verify` changes from "solve all, check all" to: for each task in order, run its steps, then its checks must
pass. One deploy per lab as today; this proves every fast-forward prefix.

**Export.** `mira course export [--format md|json]` writes a summary: labs, tasks done, hints used, assisted and
replayed checks, time active. No personal data beyond what is in `progress.json`.

**CLI.** `mira course` (text map + status), `mira course --json`, `mira course resume [lab]`, `mira course export`,
`mira course redo <task>` (fast-forward to that task's start in the running lab: reset + replay earlier tasks; clears
that task's `assisted`/`replayed` marks so the learner can earn them), `mira course forget [lab]` (confirm prompt).

## 6. Visual curriculum map (panel)

`mira lab panel` gets a **Course** view, served whether or not a lab is running (today's view becomes **Lab**).
`GET /api/course` returns the map; `POST /api/course/resume` starts a resume (same guards as existing write routes:
127.0.0.1, DNS-rebinding and cross-site protection). Sketch:

```text
 Course  ·  6 of 11 labs done  ·  hints 14  ·  assisted 2           [ Lab ]  [ Course ]

 M0 RDMA basics ✓ ─ M1 Lossy RoCE ✓ ─ M2 Traffic classes ✓ ─ M3 PFC lossless ◐ 2/4 ─┬─ M4 PFC failures ○
                          │                                              [Resume t3]  └─ M5 ECN/DCQCN ○ ─ M6 ○ ─ M7 ○
                          └─ M8 iWARP vs RoCE ✓          M9 InfiniBand mgmt ✓ (from M0)          M10 capstone ○
 ✓ done   ◐ in progress (tasks)   ○ not started   ◆ assisted checks   "recommended first: M3" on locked-looking nodes
```

Clicking a lab shows its summary, tasks with status, hints used, assisted/replayed marks and a Start/Resume button.
Layout and styling are the builder's (reuse panel CSS; no new frontend framework).

## 7. `mira mcp` (D86, D88)

stdio transport; `mira mcp` takes the usual global flags (`--context`). It serves:

**Server instructions (the teacher persona).** Teach like a patient human lab instructor: orient the learner (course
position, current task) at the start; ask before telling (Socratic); connect every counter to the concept it proves;
climb the hint ladder (`next_hint`) before giving commands; demonstrate only when the learner asks, and say what will
change first; mention real-vs-modelled limits when they matter; never claim to have run something it hasn't; keep
answers short and lab-focused. Text lives in an embedded markdown file so it can be tuned without code changes.

**Resources.** `mira://course` (map + progress), `mira://lab/{id}/readme`, `.../tasks` (tasks, checks, current status),
`.../teacher` (teacher notes, D89), `.../real-vs-modelled`. Resource content is also reachable via tools, because some
harnesses don't surface resources.

**Tools** (annotations in brackets):

| Tool | Does | Annotations |
|---|---|---|
| `course_status` | progress, map, current lab/task, what's next | readOnly |
| `lab_status` | active lab, nodes, telemetry URL, last check results | readOnly |
| `lab_info` | README / tasks / teacher notes / real-vs-modelled of a lab | readOnly |
| `run_checks` | run checks of a task (records progress, same path as CLI) | readOnly=false, idempotent |
| `next_hint` | reveal the next hint of a check (same counter as CLI/panel) | readOnly=false |
| `show` | run a read-only command on a lab node from an allowlist (`mira-cli show ...`, `rdma statistic/link/res show`, `mira-dcb ... show`, `ip -s/-j ...`, `ethtool -S`, `cat /root/results/*`) | readOnly |
| `query_metrics` | PromQL instant/range query against the lab's VictoriaMetrics (if telemetry is on) | readOnly |
| `apply` | run one command on a lab node (demonstration) | destructive |
| `demo_fix` | run the solution steps of one task (demonstration) | destructive |
| `start_lab` / `resume` / `redo_task` / `reset_lab` / `stop_lab` | lifecycle via the engine | destructive (start: not) |

All node commands run only inside the active lab's containers through the engine's runner; node names are validated
against the lab topology; `mira mcp` itself runs nothing on the host. `show` is read-only. `apply` and `demo_fix` run
as root in the privileged lab containers on the lab VM (which can reach the learner's home directory through Colima's
mount), and only after the learner agrees. The `show` allowlist is matched on the parsed argv (no shell
metacharacters); anything else must go through `apply`.

**Assisted marking (D88).** `apply` and `demo_fix` record a demonstration against the current task. From then until
`redo_task` on that task, any of its checks that newly pass are recorded `by: assisted`, and every check of the task
counts all its hints as revealed. The config stays in place so the lesson continues. Marking is per **task**, not per
check touched: the server can't tell which checks an arbitrary `apply` affected, and over-marking is the honest
direction; `redo_task` clears it (my call). `apply` is unrestricted inside the lab's containers by design (the lab
is a sandbox); the guards are the container boundary, node-name validation and the harness's consent prompt. `demo_fix` refuses unless the
call carries `learner_asked: true` (a nudge the persona must set honestly; the server can't verify it).

**Prompts.** `start` (start or resume my course), `stuck` (help with the failing check), `explain` (explain what I'm
seeing on this node/counter), `quiz` (check my understanding of the current task's concepts). Each injects the current
course/lab context.

**Long operations.** `start_lab`, `resume`, `redo_task`, `reset_lab`, `demo_fix` can take minutes: send MCP progress
notifications per phase; respect cancellation; the engine lock prevents concurrent lab changes from CLI and MCP.
The lock is held per operation, as in the CLI. A call that needs the lock while another operation holds it waits up
to 10 s, then returns "busy: <operation> in progress" (read-only tools that don't need the lock, like `course_status`,
answer at once). If the harness kills `mira mcp` mid-operation, cleanup is the same as a CLI Ctrl-C: the lab is
recorded before deploy, so `mira lab stop` (or `stop_lab`) cleans it up. `run_checks` behaves exactly like
`mira lab check`; replay runs each task's checks after that task's steps, as `verify` does (my calls).
Each process (CLI, panel, MCP) uses its own resolved docker context; progress is context-independent.

## 8. Teacher notes (D89)

`labs/<id>/teacher.md` for all 11 labs (M0–M10), embedded like the rest of the lab. Fixed sections:
learning goals; the concept behind each task; per check: what it proves, which counter shows it, a good Socratic
question, common misconceptions; pitfalls of the sim (from real-vs-modelled); "if the learner is stuck" escalation
beyond the hints. Drafted by Opus from the lab's README/solution/findings, skimmed by the user. Not published to the
docs site (it spoils the labs); not secret either (it's in the repo).

## 9. README and docs (D90)

- README: a section near the top, "Learn with your own AI tutor": what it does, a short real transcript excerpt
  (from a recorded session, not invented), the 3-line setup (`mira mcp` config entry), link to the docs page.
- Docs page `docs/tutor.md` ("Learn with your own AI tutor"): setup per harness, what the teacher can and can't do,
  demonstrations and assisted marks, privacy (the project sends nothing anywhere; the harness's own provider sees
  the conversation), course progress and resume. Plus `docs/reference/` entries for `mira mcp` and `mira course`.
- A short recorded session (GIF/MP4) of the user's real session (D91).
- "Works with X" lists only harnesses tested end to end (setup, a hint, a check, a demonstration). Claude Code is the
  first; others as tested.

## 10. Testing and gate

- Unit (pure, no network): progress store (schema, upgrade rules, by-marks, time accounting), labspec `task` tags
  and `requires` validation, `show` allowlist parser, assisted marking, course map JSON. MCP server via the SDK's
  in-memory transport with a fake runner/engine (tool list, annotations, schemas, error paths).
- `mira lab verify` per-task replay (§5) for all labs, in `smoke-all` on both VMs (replaces the old verify flow).
- `mcp-it` smoke leg: start a throwaway lab via an MCP test client, `run_checks`, `next_hint`, `show`, `demo_fix`
  (assisted mark), `redo_task`, `stop`; `resume` mid-lab; destroy on exit pass or fail.
- Tutor quality (D91): first a Claude Code subagent role-plays a learner through a short script per lab (start, get
  stuck, ask for a demo, pause, resume) in Claude Code; findings tune the persona and teacher notes. Then the user
  runs one real session in Claude Code, which supplies the README transcript and the recording and makes Claude Code
  the first "tested" harness. No AI in CI (D85).

## 11. Left to the builder

Package layout under `cli/internal/` (`mcp`, `course`); exact tool argument schemas; progress file locking details;
panel map rendering; how `time_active` treats a crashed session; exact persona wording (tuned in the quality pass);
the export Markdown layout; order of work.
