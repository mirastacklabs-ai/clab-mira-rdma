# P8 MCP tutor and course progress: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `mira mcp` turns any MCP-capable AI harness into a lab teacher, backed by a local course tracker with a
visual curriculum map and pause/resume (fast-forward) across all labs.

**Architecture:** Two new Go packages under `cli/internal/`: `course` (pure progress store, map, export) and `mcp`
(MCP server over the lab engine). The lab engine (`cli/internal/lab`) gains progress hooks, per-task solution replay
(resume, redo, demo) and per-task `verify`. Labs gain `requires:`, task-tagged solution steps and `teacher.md`. The
panel gains a Course view. New cobra commands `mira course` and `mira mcp`.

**Tech Stack:** Go 1.26 (cobra), official Go MCP SDK `github.com/modelcontextprotocol/go-sdk` (pinned), embedded
static panel (vanilla JS/CSS), containerlab labs, `make` in containers on Colima.

**Spec:** [p8-tutor.md](p8-tutor.md) (D85–D91, plan §14). Read it first; this plan cites its sections.

## Global Constraints

- Builds, tests, lints in containers: `make DOCKER="docker --context colima" lint go-test go-lint go-build docs-build`.
  Install nothing on the host.
- SPDX header on every new source file (`// SPDX-License-Identifier: Apache-2.0`); commits `git commit -s`; stage
  files by name; branch `p8-tutor` off `main` after `p8-design` merges (or off `p8-design`).
- The MCP server never runs anything on the host or the VM: node commands only via `runner.Exec.Run` on
  `runner.ContainerName(activeLab, node)` with `node` validated against the lab topology.
- `Verify` never reads or writes `progress.json` or `state.json` (as today for state).
- Progress file: `$MIRA_HOME/progress.json`, `"version": 1`, atomic write (temp + rename, like `Store.Save`), written
  only under the engine lock (`e.lock`).
- Progress marks: `by` ∈ `learner | assisted | replayed`. A check passed during a demo window or replay is never
  `learner`. Assisted marking is per task (spec §7).
- Time accounting (my call, closes spec §11): `time_active` += gap between consecutive engine events of the same lab
  instance, each gap capped at 15 min; no event = no time.
- `requires:` is advisory: nothing ever refuses to start because of it.
- "Works with X" claims only for harnesses tested end to end (D90); Claude Code first (D91).
- Release after the gate: `v1.1.0` (minor: new features, no breaking CLI change).
- Every subagent brief repeats: ONE waiter per job that exits on `FAIL|ERROR|level=fatal|Traceback|exit [1-9]`,
  success or job death (never plain `sleep`); report blockers at once and stop; tear down labs
  (`containerlab destroy --cleanup`) and check `docker ps` after every lab run; never modify the Colima `default`
  profile; lab VMs stay up (memory: keep VMs running).

## Review Focus

1. **Engine output corrupting the MCP stream.** `lab.Engine` prints to `Out`; under `mira mcp` stdout is the
   JSON-RPC channel. Expect every engine message to arrive as tool-result text or progress notifications, never on
   stdout. Test in Task 8 (`TestToolsNeverWriteStdout`).

2. **A corrupt or newer `progress.json`.** Expect `mira lab` commands to keep working with a one-line warning, and a
   newer-version file never to be overwritten. Test in Task 2 (`TestLoadNewerVersionReadOnly`, `TestLoadCorrupt`).

3. **Shell injection and path traversal through `show`.** `mira-cli show x; rm -rf /`, `$(...)`, backticks,
   newlines, `cat /root/results/../../etc/shadow`. Expect a refusal that points to `apply`. Test in Task 7.

4. **Resume while another lab is active in this docker context** (or the same lab already running). Expect a clear
   error naming the active lab and `mira lab stop`, with no state or progress change. Test in Task 4.

5. **Harness killed or Ctrl-C mid-resume / mid-demo.** Expect the lab to stay recorded as active (so `mira lab stop`
   cleans it), no partial progress marks from the interrupted replay, and no `learner` marks from a cancelled run.
   Test in Task 4 (`TestResumeCancelledKeepsActiveNoMarks`).

---

### Task 1: labspec: `requires`, task-tagged solution steps, `teacher.md`

**Files:**

- Modify: `cli/internal/labspec/spec.go` (Manifest, Step, `Validate`)
- Test: `cli/internal/labspec/spec_test.go`, testdata under `cli/internal/labspec/testdata/`

**Interfaces:**

- Produces: `` Manifest.Requires []string `yaml:"requires" json:"requires,omitempty"` ``;
  `` Step.Task string `yaml:"task"` ``; `func (l *Lab) StepsForTasks(ids []string) []Step` (steps whose `Task` is in
  `ids`, file order); `func (l *Lab) TasksBefore(id string) []string` (task ids before `id`, in `Tasks` order);
  `func ValidateCourse(labs []*Lab) error` (every `requires` id exists, no cycles); `const TeacherFile = "teacher.md"`.

- [ ] **Step 1: Write failing tests**
  - `TestStepTaskTagsAllOrNone`: a lab with one tagged and one untagged step fails `Validate` with
    `solution step 2: task is required once any step has one`.
  - `TestStepTaskUnknown`: `task: t9` with no task t9 → error `solution step 1: unknown task "t9"`.
  - `TestStepTasksInOrder`: steps tagged t2 then t1 → error `solution step 2: task t1 comes after task t2`.
  - `TestStepsForTasks`: tagged lab, `StepsForTasks([]string{"t1"})` returns exactly the t1 steps in order.
  - `TestValidateCourseCycle`: m-a requires m-b, m-b requires m-a → error containing `cycle`.
  - `TestValidateCourseUnknown`: `requires: [nope]` → error `lab m-a requires unknown lab "nope"`.
  - `TestTeacherFileRequiredWhenPresentHeadings`: a `teacher.md` lacking `## Learning goals` fails `Validate`
    (headings: `## Learning goals`, `## Concepts by task`, `## Checks`, `## Sim pitfalls`, `## If stuck`).
- [ ] **Step 2: Run** `make DOCKER="docker --context colima" go-test` → the new tests FAIL.
- [ ] **Step 3: Implement** the fields, helpers and rules above in `spec.go`; call `ValidateCourse` from `Load`.
  `teacher.md` stays optional in this task (Task 10 makes it required for `labs/m*`).
- [ ] **Step 4: Run** `make ... go-test` → PASS (existing embedded labs still load: untagged = valid).
- [ ] **Step 5: Commit** `labspec: requires, task-tagged solution steps, teacher.md headings`.

### Task 2: `course` package: progress store, map, export (pure)

**Files:**

- Create: `cli/internal/course/progress.go`, `cli/internal/course/map.go`, `cli/internal/course/export.go`
- Test: `cli/internal/course/progress_test.go`, `map_test.go`, `export_test.go`

**Interfaces:**

- Consumes: `labspec.Lab` (Task 1: `Requires`, `Tasks`, `Checks`).
- Produces:
  - `type By string` with `ByLearner = "learner"`, `ByAssisted = "assisted"`, `ByReplayed = "replayed"`.
  - `type CheckProgress struct { Passed *time.Time; By By; Hints int; Attempts int }` (JSON `passed,by,hints,attempts`).
  - `type LabProgress struct { Status string; Started, LastActive time.Time; TimeActive time.Duration; CurrentTask,
    LabDigest string; Checks map[string]*CheckProgress }` (JSON snake_case; `time_active` in seconds).
  - ``type Progress struct { Version int; Labs map[string]*LabProgress; ReadOnly bool `json:"-"` }``.
  - `type File struct{ Path string }` with `Load() (*Progress, error)` and `Save(*Progress) error`.
  - `func (p *Progress) RecordCheck(l *labspec.Lab, checkID string, pass bool, by By, now time.Time)`,
    `RecordHint(l, checkID string, n int, now)`, `Touch(l, now)` (time accounting), `ClearTask(l, taskID string)`
    (drops `assisted`/`replayed` passes of that task's checks), `Refresh(l)` (status, current_task, digest).
  - `func LabDigest(l *labspec.Lab) string` (sha256 of `lab.yaml` bytes, hex, first 12).
  - `type Map struct { Labs []MapLab; Done, Total, Hints, Assisted int }`, `MapLab{ ID, Module, Title, Summary,
    Status, CurrentTask string; TasksDone, Tasks, Hints, Assisted, Replayed int; Requires []string;
    RecommendedFirst []string; Updated bool }`; `func BuildMap(labs []*labspec.Lab, p *Progress) Map`.
  - `func ExportMarkdown(m Map, p *Progress) string`, `func ExportJSON(m Map, p *Progress) ([]byte, error)`.

- [ ] **Step 1: Write failing tests** (table-driven, fixed clock, labs from `labspec` testdata):
  - `TestLoadMissingIsEmpty`: no file → `Version 1`, empty `Labs`, no error.
  - `TestLoadCorrupt`: garbage → error mentioning the path and "move it aside"; caller decides (Task 3 warns).
  - `TestLoadNewerVersionReadOnly`: `"version": 2` → `ReadOnly == true`; `Save` returns an error and leaves the
    file byte-identical.
  - `TestRecordCheckFirstPassWins`: pass by `learner`, then pass by `replayed` → stays `learner`, `Passed` unchanged.
  - `TestRecordCheckAssistedNotUpgraded`: `assisted` then a later `learner` pass in the same task → stays `assisted`
    until `ClearTask`; after `ClearTask` a `learner` pass records `learner`.
  - `TestHintsKeepMax`: `RecordHint` 2 then 1 (after reset) → 2.
  - `TestTouchCapsGap`: events at 0, 10 min, 50 min → `TimeActive == 25 min` (10 + capped 15).
  - `TestRefreshStatusAndCurrentTask`: all t1 checks passed → `CurrentTask == "t2"`, `Status == "in_progress"`; all
    passed → `done`, `CurrentTask == ""`.
  - `TestUnknownIDsKeptIgnored`: progress has check `old-x` not in the lab → kept after save, not counted in the map.
  - `TestDigestChangeMarksUpdated`: stored digest differs → `MapLab.Updated == true`, nothing reset.
  - `TestRecommendedFirst`: M5 requires M3, M3 not done → `RecommendedFirst == ["m3-pfc-lossless"]`.
  - `TestExportMarkdownGolden`: compare with `testdata/export.md`.
- [ ] **Step 2: Run** `make ... go-test` → FAIL (package missing).
- [ ] **Step 3: Implement** the package. Labs are ordered by `Module` number (M0..M10) in `BuildMap`.
- [ ] **Step 4: Run** `make ... go-test go-lint` → PASS.
- [ ] **Step 5: Commit** `course: progress store, curriculum map, export`.

### Task 3: engine progress hooks and demo/replay marking

**Files:**

- Modify: `cli/internal/lab/engine.go`, `cli/internal/lab/state.go`, `cli/internal/lab/status.go`
- Test: `cli/internal/lab/progress_test.go` (new), reuse fakes in `lab_test.go`

**Interfaces:**

- Consumes: `course.File`, `course.Progress` methods (Task 2).
- Produces:
  - `Engine.Progress *course.File` (nil = disabled; `Verify` never uses it).
  - `` Active.Demo map[string]bool `json:"demo,omitempty"` `` (task id → demonstration window open) and
    `` Active.Replaying bool `json:"replaying,omitempty"` ``.
  - `func (e *Engine) markBy(a *Active, task string) course.By` (replaying → `replayed`; `a.Demo[task]` →
    `assisted`; else `learner`).
  - `func (e *Engine) updateProgress(l *labspec.Lab, f func(p *course.Progress))` — called with the lock held;
    loads, applies, `Refresh`es, saves; on load error prints `warning: progress not recorded: <err>` to stderr once
    and continues.
  - `Stop` prints, when the lab's `CurrentTask` has some but not all checks passed:
    `<task> is unfinished; resume restarts it from the beginning.`

- [ ] **Step 1: Write failing tests** (fake Exec/Clab as in `lab_test.go`, temp `$MIRA_HOME`):
  - `TestCheckRecordsLearnerPass`: start, check passes t1-a → progress `t1-a.by == learner`, `attempts == 1`.
  - `TestHintRecordsMax`: two `Hint` calls on a failing check → progress `hints == 2`; after `Reset`, one more →
    still 2 in progress, 1 in state.
  - `TestDemoWindowMarksAssisted`: `a.Demo["t2"] = true` then checks of t2 pass → `assisted`; t1 checks passing in
    the same run → `learner`.
  - `TestStopWarnsUnfinishedTask`: t2 half passed → `Stop` output contains `t2 is unfinished`.
  - `TestProgressCorruptDoesNotBreakCheck`: corrupt `progress.json` → `Check` succeeds, stderr warning once, file
    untouched.
  - `TestVerifyNeverTouchesProgress`: `Verify` with `Progress` set → file absent afterwards.
  - `TestProgressIndependentOfContext`: same lab checked under `Context "a"` then `"b"` → one `LabProgress`.
  - `TestStartNotesRecommendedFirst`: start M5 with M3 not done → output contains
    `Recommended first: m3-pfc-lossless (not required)`; the lab still starts.
- [ ] **Step 2: Run** `make ... go-test` → FAIL.
- [ ] **Step 3: Implement** the hooks: `Start` (Touch, status `in_progress`), `recordResults` and `Hint`/`HintText`
  (RecordCheck/RecordHint with `markBy`), `Reset` (Touch; clears `Demo`), `Stop` (Touch, warning); `Start`
  prints the recommended-first note from `course.BuildMap`. Wire
  `Progress: &course.File{Path: filepath.Join(home, "progress.json")}` in `cli/cmd/mira/lab.go`.
- [ ] **Step 4: Run** `make ... go-test go-lint` → PASS.
- [ ] **Step 5: Commit** `lab: record course progress; demo and replay marks`.

### Task 4: engine replay: per-task verify, Resume, RedoTask, DemoFix, Apply

**Files:**

- Modify: `cli/internal/lab/engine.go` (`applySolution`, `Verify`); Create: `cli/internal/lab/replay.go`
- Test: `cli/internal/lab/replay_test.go`

**Interfaces:**

- Consumes: `Lab.StepsForTasks`, `Lab.TasksBefore` (Task 1); progress hooks (Task 3).
- Produces:
  - `func (e *Engine) applySteps(ctx, l, name string, steps []labspec.Step) error` (`applySolution` becomes a call
    with all steps).
  - `func (e *Engine) Resume(ctx context.Context, labID string) (task string, err error)` — `labID == ""` → most
    recent `in_progress` lab by `LastActive`; error `no lab in progress; start one with mira lab start <lab>` if none.
    Starts the lab, sets `Replaying`, replays `TasksBefore(CurrentTask)` task by task, runs that task's checks after
    its steps (each must pass, else error `resume stopped: check <id> failed after replaying <task>: <reason>`, lab
    left running), clears `Replaying`, returns the landing task.
  - `func (e *Engine) RedoTask(ctx context.Context, task string) error` — active lab only; `Reset`, replay tasks
    before `task` as in Resume, `ClearTask(task)`, `delete(a.Demo, task)`.
  - `func (e *Engine) DemoFix(ctx context.Context, task string) (out string, err error)` — sets `a.Demo[task]`,
    sets hints of the task's checks to `len(Hints)` in state and progress, runs `StepsForTasks([task])`.
  - `func (e *Engine) Apply(ctx context.Context, node, cmd string) (out string, exit int, err error)` — validates
    `node` against the topology, sets `a.Demo[currentTask]`, runs `cmd` via `Exec.Run` (limit `defaultStepLimit`).
  - `Verify`: after the "checks before solution" phase, for each task in order: `applySteps(StepsForTasks([t]))`,
    then that task's checks must all pass (error `task <t>: checks failing after its steps: ...`), then a final
    all-checks run must pass. Untagged labs keep today's flow.
- [ ] **Step 1: Write failing tests** (fakes record executed commands):
  - `TestVerifyPerTask`: 2-task lab; t1 steps run, then t1 checks, then t2 steps, then t2 checks (assert order).
  - `TestVerifyPerTaskFailsEarly`: t1 check fails after t1 steps → error names `task t1`, t2 steps never run.
  - `TestResumeReplaysPriorTasks`: progress current_task t3 → steps of t1,t2 run, not t3; returns `t3`; t1/t2 checks
    previously `learner` stay `learner`, unpassed ones become `replayed`.
  - `TestResumeDefaultsToMostRecent`: two in-progress labs → the newer `LastActive` is resumed.
  - `TestResumeWhileActiveFails`: a lab is active → error contains the active lab id and `mira lab stop`; state and
    progress byte-identical (Review Focus 4).
  - `TestResumeCancelledKeepsActiveNoMarks`: cancel ctx during replay → lab still in state, no new progress marks
    (Review Focus 5).
  - `TestResumeMissingCurrentTask`: progress current_task `t9` (gone) → lands on first task with an unpassed check.
  - `TestRedoTaskClearsMarks`: t2 assisted → after `RedoTask("t2")` t2 checks unpassed, `Demo` cleared, t1 replayed.
  - `TestDemoFixMarksAssistedAndHints`: after `DemoFix("t2")` and a check run → t2 checks `assisted`, hints == max.
  - `TestApplyRejectsUnknownNode`: node `host` → error `unknown node "host" in lab <id>`; nothing executed.
- [ ] **Step 2: Run** `make ... go-test` → FAIL.
- [ ] **Step 3: Implement** in `replay.go`; hold the engine lock per operation as `Reset` does.
- [ ] **Step 4: Run** `make ... go-test go-lint` → PASS.
- [ ] **Step 5: Commit** `lab: per-task verify, resume, redo, demo and apply`.

### Task 5: tag all 11 labs and add the course graph (lab gate)

**Files:**

- Modify: `labs/m0-*/lab.yaml` … `labs/m10-*/lab.yaml` (`requires:`, `task:` on every solution step; reorder or
  split steps where a task's steps aren't contiguous; a step that only produces evidence goes to the task whose
  checks read it)

**Interfaces:**

- Consumes: Task 1 validation, Task 4 per-task `Verify`.
- Produces: tagged labs; `requires` per spec §5: m1←m0, m2←m1, m3←m2, m4←m3, m5←m3, m6←m5, m7←m6, m8←m1, m9←m0,
  m10←{m4,m5,m6}.

- [ ] **Step 1:** Tag M0–M3 first; `make ... go-test` (embedded labs validate) → PASS.
- [ ] **Step 2:** Run `make labs-verify` style gate for those labs on arm64:
  `cli/bin/mira lab verify <lab> --verbose --context colima-mira` (one waiter per run, exits on `FAIL|ERROR|exit
  [1-9]` or job death). Expected: `PASS` per lab with per-task phases in the output.
- [ ] **Step 3:** Tag M4–M10 the same way; verify each on arm64.
- [ ] **Step 4:** Run the full gate on both VMs: `caffeinate -i make smoke-all` → summary `labs: PASS` for aarch64
  and x86_64. (Measuring runs hold a VM alone, D83.) If a lab's checks only pass after a later task's steps, report
  it (it is a lab design question) instead of loosening a check.
- [ ] **Step 5: Commit** per module group: `labs: task-tag solution steps and requires (M0–M3)` etc.

### Task 6: `mira course` commands

**Files:**

- Create: `cli/cmd/mira/course.go`; Modify: `cli/cmd/mira/main.go` (register), extract the engine factory from
  `lab.go` into `cli/cmd/mira/engine.go` so `lab`, `course`, `mcp` share it
- Test: `cli/cmd/mira/course_test.go`; regenerate `docs/reference/cli.md` (`make docs-ref`)

**Interfaces:**

- Consumes: `course.BuildMap`, `Export*` (Task 2); `Engine.Resume`, `RedoTask` (Task 4).
- Produces: `func newEngine(out io.Writer, dockerContext string, color bool) (*lab.Engine, error)` in `engine.go`;
  commands `mira course [--json]`, `mira course resume [lab]`, `mira course redo <task>`,
  `mira course export [--format md|json] [-o file]`, `mira course forget [lab] [--yes]`.

- [ ] **Step 1: Write failing tests:** `TestCourseText` (golden text map with ✓ ◐ ○ ◆ markers for a fixture
  progress), `TestCourseJSONMatchesBuildMap`, `TestCourseForgetNeedsConfirm` (no `--yes`, answer "n" → file
  unchanged), `TestCourseResumePrintsLanding` (fake engine → `Resumed m3-pfc-lossless at t3: Size the headroom`).
- [ ] **Step 2: Run** → FAIL. **Step 3: Implement.** **Step 4: Run** `make ... go-test go-lint docs-ref` → PASS,
  `docs/reference/cli.md` updated.
- [ ] **Step 5: Commit** `mira course: map, resume, redo, export, forget`.

### Task 7: MCP command guard (`show` allowlist), pure

**Files:**

- Create: `cli/internal/mcp/guard.go`; Test: `cli/internal/mcp/guard_test.go`

**Interfaces:**

- Produces: `func ParseReadOnly(cmd string) ([]string, error)` (argv if allowed, else error
  `not a read-only command; use apply (a demonstration) for this`), `func ShellJoin(argv []string) string`
  (single-quoted, for `Exec.Run`'s `sh -c`).
- Allowlist (argv after splitting on whitespace; reject any of `` ;|&$`<>(){}\ `` quotes, newline, glob `*?[`
  except in `cat` file names under `/root/results/`):
  `mira-cli show …`; `mira-dev`; `rdma (statistic|link|dev|res) show …`; `mira-dcb <obj> show …`;
  `ip [-s|-d|-j|-4|-6 …] (link|addr|route|neigh) [show|list …]`; `ethtool -S <dev>`; `tc -s (qdisc|class|filter) show …`;
  `ibv_devinfo …`, `ibstat`, `ibnetdiscover`, `sminfo`, `ibroute …`, `iblinkinfo`; `cat /root/results/<name>` (no
  `..`, no `/` after the dir).

- [ ] **Step 1: Write failing tests** `TestParseReadOnly` table: allowed (`mira-cli show pfc counters --json`,
  `rdma statistic show link rxe0/1`, `mira-dcb pfc show dev eth1`, `ip -j -s link show eth1`, `cat
  /root/results/t2_pfc.json`) and refused (`mira-cli config interface pfc …`, `mira-cli show x; rm -rf /`,
  `rdma statistic show $(mira-dev)`, `` echo `id` ``, `ip link set eth1 down`, `cat /root/results/../../etc/shadow`,
  `cat /etc/passwd`, `"mira-cli show\nreboot"`); `TestShellJoinRoundTrip`.
- [ ] **Step 2–4:** FAIL → implement → `make ... go-test` PASS.
- [ ] **Step 5: Commit** `mcp: read-only command guard`.

### Task 8: MCP server: instructions, resources, tools, prompts

**Files:**

- Create: `cli/internal/mcp/server.go`, `tools.go`, `resources.go`, `prompts.go`, `metrics.go`,
  `cli/internal/mcp/teacher/instructions.md`, `cli/internal/mcp/teacher/prompts/{start,stuck,explain,quiz}.md`
- Modify: `cli/go.mod`/`go.sum` (add the SDK, pin the version `go get` resolves), `THIRD_PARTY_NOTICES`
  (`make third-party-notices`)
- Test: `cli/internal/mcp/server_test.go` (SDK in-memory transports, fake `Backend`)

**Interfaces:**

- Consumes: Tasks 2–4, 7; `lab.StatusDoc`, `Engine.HintText`, `Engine.Check`.
- Produces:
  - `type Backend interface` covering: `StatusDoc`, `Check(ctx, task)`, `HintText(ctx, check)`, `Course()`,
    `LabInfo(id, part string) (string, error)` (part ∈ `readme|tasks|teacher|real-vs-modelled`), `Exec(ctx, node,
    argv)` (read-only path), `Apply`, `DemoFix`, `Start`, `Resume`, `RedoTask`, `Reset`, `Stop`, `GrafanaURL()`.
    `EngineBackend` adapts `*lab.Engine`, creating each call's engine with `Out` = a writer that forwards lines as
    MCP progress notifications and keeps them for the tool result.
  - `func NewServer(b Backend, version string) *mcp.Server`.
  - Tools exactly as spec §7 table: `course_status`, `lab_status`, `lab_info`, `run_checks`, `next_hint`, `show`,
    `query_metrics`, `apply`, `demo_fix`, `start_lab`, `resume`, `redo_task`, `reset_lab`, `stop_lab`. Annotations:
    read-only tools `ReadOnlyHint: true`; `run_checks` `IdempotentHint: true`; `apply`, `demo_fix`, `resume`,
    `redo_task`, `reset_lab`, `stop_lab` `DestructiveHint: true`. `demo_fix` input `{task string, learner_asked
    bool}`; `learner_asked != true` → tool error `demonstrations run only when the learner asks; ask them first`.
  - Busy rule: an operation needing the lock waits ≤ 10 s then returns `busy: <operation> in progress`.
  - Resources: `mira://course`, `mira://lab/{id}/readme|tasks|teacher|real-vs-modelled` (template).
  - `query_metrics {query, range?}` → GET `<GrafanaURL>/api/datasources/proxy/uid/mira-vm/api/v1/query[_range]`;
    no telemetry → tool error `telemetry is off for this lab (started with --no-telemetry)`.
  - Instructions (Opus writes the text): spec §7 persona; embedded via `//go:embed teacher`.
- [ ] **Step 1: Spike (≤ 30 min):** against the pinned SDK, confirm the in-memory transport, tool annotations,
  resource templates, prompts and progress-notification API names; confirm the Grafana proxy answers a PromQL query
  as anonymous Viewer on a running lab (arm64). Record the result in the task report; if the proxy refuses, use
  `docker exec` into the `vm` node instead and say so.
- [ ] **Step 2: Write failing tests:**
  - `TestToolListAndAnnotations`: 14 tools, names and annotation flags exactly as above.
  - `TestToolsNeverWriteStdout` (Review Focus 1): replace `os.Stdout` with a pipe during a `start_lab` call on a
    fake backend that writes to its `Out`; pipe stays empty; result text contains the backend's lines.
  - `TestDemoFixNeedsLearnerAsked`; `TestShowRefusesNonReadOnly` (uses Task 7 guard);
    `TestShowRejectsUnknownNode`; `TestBusyAfter10s` (fake lock held; fake clock).
  - `TestResourcesListed` (course + 4 per lab templates); `TestLabInfoMatchesResource`.
  - `TestPromptsInjectContext`: `stuck` prompt text contains the current lab id and first failing check id.
  - `TestQueryMetricsNoTelemetry`; `TestQueryMetricsProxyPath` (httptest server asserts the path and query).
- [ ] **Step 3: Run** → FAIL. **Step 4: Implement.** **Step 5: Run** `make ... go-test go-lint` → PASS.
- [ ] **Step 6: Commit** `mcp: tutor server (instructions, resources, tools, prompts)`.

### Task 9: `mira mcp` command and `mcp-it` smoke leg

**Files:**

- Create: `cli/cmd/mira/mcp.go`; `cli/cmd/mira-mcp-it/main.go` (dev-only client, not released);
  `validation/p8-tutor/mcp-it.sh`
- Modify: `cli/cmd/mira/main.go`, `Makefile` (`mcp-it` target, new `smoke-all` leg after `traffic-it`),
  `.goreleaser.yaml` only if needed to keep `mira-mcp-it` out of releases

**Interfaces:**

- Consumes: `mcp.NewServer`, `newEngine` (Task 6).
- Produces: `mira mcp [--context]` (stdio; stderr for logs); `mcp-it.sh` exits 0 only if every step passes.

- [ ] **Step 1: Write failing test** `TestMCPCommandServesInitialize` (run the cobra command with in-memory pipes,
  send `initialize`, expect `serverInfo.name == "mira"` and non-empty `instructions`).
- [ ] **Step 2–4:** FAIL → implement `mira mcp` with `mcp.StdioTransport` → PASS.
- [ ] **Step 5:** `mira-mcp-it` drives `mira mcp` via the SDK command transport against a throwaway lab
  (`m0-rdma-basics`, unique name): `start_lab` → `run_checks` (some fail) → `next_hint` → `show mira-dev` →
  `demo_fix t1 learner_asked=true` → `run_checks t1` (assisted in `course_status`) → `redo_task t1` (marks cleared)
  → `stop_lab` → `resume` (lands on t1) → `stop_lab`. Destroys the lab on exit, pass or fail. Prints
  `mcp-it: PASS` / `mcp-it: FAIL <step>`.
- [ ] **Step 6:** Run `make mcp-it` on arm64, then `caffeinate -i make smoke-all` (both VMs) → `mcp-it: PASS` per
  arch; `docker ps` clean afterwards.
- [ ] **Step 7: Commit** `mira mcp command and mcp-it gate leg`.

### Task 10: teacher notes for M0–M10 (Opus drafts, user skims)

**Files:**

- Create: `labs/<id>/teacher.md` × 11; Modify: `cli/internal/labspec/spec.go` (require `teacher.md` for labs
  whose `module` starts with `M`), test `TestEmbeddedLabsHaveTeacherNotes` in `cli/internal/labspec/spec_test.go`

**Interfaces:**

- Consumes: Task 1 headings rule; each lab's `README.md`, `solution.md`, `lab.yaml`, and its findings under
  `docs/findings/`.
- Produces: one `teacher.md` per lab with the five headings; under `## Checks` one `### <check id>` per check with
  *Proves*, *Counter*, *Ask*, *Misconceptions*.

- [ ] **Step 1:** Failing test `TestEmbeddedLabsHaveTeacherNotes` → FAIL.
- [ ] **Step 2:** Opus drafts M0–M3, user skims one (M3) to set tone; then M4–M10.
- [ ] **Step 3:** `make ... go-test lint-md` → PASS. **Step 4: Commit** per batch `labs: teacher notes (M0–M3)`.

### Task 11: panel Course view

**Files:**

- Modify: `cli/internal/panel/panel.go` (routes, Backend), `cli/internal/panel/static/{index.html,panel.js,panel.css}`
- Test: `cli/internal/panel/panel_test.go`

**Interfaces:**

- Consumes: `course.BuildMap` (Task 2), `Engine.Resume` (Task 4).
- Produces: `Backend.Course() (*course.Map, error)`, `Backend.Resume(ctx, labID string) (string, error)`;
  `GET /api/course`, `POST /api/course/resume {lab}` (same origin/rebinding guards as `/api/check`); the panel
  starts with no active lab and opens on Course in that case.

- [ ] **Step 1: Failing tests:** `TestCourseAPI` (JSON equals `BuildMap` for a fake), `TestResumeRequiresSameOrigin`,
  `TestPanelServesWithoutActiveLab` (`/` 200, `/api/status` 404 JSON `{"error":"no active lab"}`).
- [ ] **Step 2–4:** FAIL → implement (map per spec §6 sketch: path of lab nodes with ✓ ◐ ○ ◆, side panel with
  tasks and Resume; reuse panel CSS, no framework) → PASS.
- [ ] **Step 5:** Visual check in a browser on arm64 with fixture progress (screenshot in the task report).
- [ ] **Step 6: Commit** `panel: course view and resume`.

### Task 12: docs and README (D90)

**Files:**

- Create: `docs/tutor.md`; Modify: `README.md` (section "Learn with your own AI tutor" near the top),
  `mkdocs.yml` nav, `docs/getting-started.md` (one paragraph + link), `docs/labs/index.md` (course map and
  resume), `docs/faq.md` (privacy: the project sends nothing; the harness's provider sees the conversation),
  `docs/changelog.md`

- [ ] **Step 1:** Write `docs/tutor.md`: setup per harness (Claude Code tested; others listed as "should work, not
  yet tested" without claims), what the teacher can/can't do, demonstrations and assisted marks, course progress,
  pause/resume contract (spec §5), privacy.
- [ ] **Step 2:** README section with the setup block
  (`{"mcpServers": {"mira": {"command": "mira", "args": ["mcp"]}}}`) and a placeholder marked
  `<!-- transcript: D91 real session -->` (filled in Task 13).
- [ ] **Step 3:** `make DOCKER="docker --context colima" lint-md docs-build` → PASS (strict).
- [ ] **Step 4: Commit** `docs: AI tutor page and README section`.

### Task 13: quality pass, real session, gate, release

- [ ] **Step 1 (agent role-play, D91):** per lab, a learner subagent (Sonnet) drives a headless tutor session
  (`claude -p` with an MCP config for `mira mcp`, `--resume` per turn) through the script: start → attempt → stuck →
  hint → ask for a demo → pause (stop) → resume. Findings (tutor gave answers unasked, skipped the ladder, wrong
  concept, claimed unrun results) → tune `instructions.md`/prompts/teacher notes (Opus). One lab VM, one lab at a
  time; destroy labs after each run.
- [ ] **Step 2 (user):** one real session in Claude Code on a lab of the user's choice, recorded (asciinema/screen
  capture → GIF/MP4 via the approved `ffmpeg`); excerpt goes into the README placeholder, recording into
  `docs/tutor.md`.
- [ ] **Step 3: QA (read-only, `qa-reviewer`, Opus):** whole branch; P0/P1 fixed before the gate.
- [ ] **Step 4: Gate:** `caffeinate -i make smoke-all` → every leg PASS on both VMs; `docker ps` clean.
- [ ] **Step 5:** PR, CI green, merge (user OK), tag `v1.1.0` (annotated), verify the release (binaries,
  checksums, cosign), update `docs/handoff.md` and plan §8 status; workspace clean.
