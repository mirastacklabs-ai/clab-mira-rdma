# Learn with your own AI tutor

`mira mcp` turns the AI assistant you already use into a lab instructor. It knows which lab and task you are on,
asks before it tells, ties each counter to the concept it proves, climbs the hint ladder before giving commands, and
remembers where you stopped last week.

The project supplies **no AI**. You bring an MCP-capable harness (the assistant app or editor you already run);
`mira` supplies the classroom: lab state, checks, hints, counters, metrics, teaching notes and a course record.

## Set up

`mira mcp` is a stdio MCP server built into the `mira` binary (see [Getting started](getting-started.md) to install
it). Add one entry to your harness's MCP configuration:

```json
{"mcpServers": {"mira": {"command": "mira", "args": ["mcp"]}}}
```

On macOS the docker context resolves automatically (`colima-mira`). To use another VM, set `MIRA_DOCKER_CONTEXT` or pass
`--context` (for example `colima-mira-amd64`) in `args`.

Then ask the assistant to start the course (the server offers a `start` prompt for this).

### Harnesses

| Harness | Status |
|---|---|
| Claude Code | Tested end to end (2026-12-09, Claude Code 2.1.340): a full M0 session with start, checks, a hint-style nudge, a demonstration marked assisted, stop and resume. |
| opencode | Tested end to end (2026-12-09, opencode 2.4.5, free model `opencode/deepseek-v4.1-flash-free`): a full M0 session with start, checks, a demonstration marked assisted and stop. opencode does not ask before running MCP tools; see below. |
| Antigravity, VS Code and other MCP-capable harnesses | Should work (plain stdio MCP), **not yet tested**. No claim is made. |

Where the entry is added differs per harness; follow that harness's own MCP documentation.

#### Claude Code

Put the JSON above in `.mcp.json` of an empty directory, then start Claude Code there with:

```sh
claude --mcp-config .mcp.json --strict-mcp-config
```

This loads only the tutor. Use `--mcp-config` rather than `--setting-sources project`, because with the latter the
project-server approval is not kept. Approve `start_lab`, `apply`, `demo_fix`, `stop_lab` and `resume` one at a
time; never choose "always allow" for them.

#### opencode

Put the server in `opencode.json` in an empty directory, then run `opencode` there:

```json
{
  "$schema": "https://opencode.ai/config.json",
  "mcp": {
    "mira": {
      "type": "local",
      "command": ["mira", "mcp"],
      "enabled": true
    }
  }
}
```

opencode runs MCP tools without asking you first, including `start_lab`, `apply`, `demo_fix`, `stop_lab` and
`resume`. The tutor is told to say what will change before it calls one, but with opencode nothing stops a call
the model decides to make. In the tested session the tutor ran the demonstration the learner asked for, but it
said the task would be marked assisted only afterwards. A message that starts with `!` is run as a shell command
in opencode, not sent to the tutor.

#### Recorded session

The tested session was run on lab M0 with Claude Code and `mira mcp`. The learner turns were typed by an AI agent
playing a new-graduate network engineer, at the maintainer's request; the tutor side is unedited. It was not a
human learner. It shows the tutor starting the lab, asking before telling, nudging with hint-style questions
(for example explaining `RDMA_CM_EVENT_REJECTED` like a TCP RST and asking what is missing on the other host),
demonstrating one fix that is recorded as assisted, and stopping and resuming the lab.
<!-- TODO(maintainer): add "[Watch the recording](<video URL>)" here once the video is uploaded -->

## What the teacher can do

- Show where you are: course map, current lab and task, what is next.
- Read lab state, run your checks (the same path as `mira lab check`) and reveal hints (the same counter as the CLI
  and the panel).
- Read counters and configs on lab nodes through a fixed allowlist of read-only commands (`mira-cli show ...`,
  `rdma statistic/link/res show`, `ip -s`, `ethtool -S`, results files), and query the lab's metrics with PromQL when
  telemetry is on.
- Use per-lab teacher notes: learning goals, the concept behind each check, common misconceptions, and Socratic
  questions. The notes are not published on this site because they spoil the labs.
- **Demonstrate**, only when you ask ("show me"): run a command on a node, or apply the solution of one task. It
  says what will change first. A command marks the task it names and your current task as assisted.
- Start, resume, redo, reset and stop labs.

## What it cannot do

- `mira mcp` itself runs nothing on your host. `show` is read-only: its commands are filtered against an allowlist
  and node names are checked against the lab topology. `apply` and `demo_fix` are different: they run commands as
  root inside the lab's containers, which are privileged and sit on the lab VM. From there a command can reach the
  VM and, through Colima's mount, your home directory. They run only after you agree, so never choose "always
  allow" for `apply` or `demo_fix` in your harness; approve each one.
- It cannot read the answers from you or mark a task done without a check passing.
- It is a language model: it can be wrong. Treat the lab's checks and counters as the ground truth, and the lab's
  "what is real and what is modelled" section as the limit of what the simulation shows. There is no RDMA NIC, so
  numbers say nothing about hardware; see the [FAQ](faq.md#what-is-real-and-what-is-modelled).

## Demonstrations and assisted marks

A demonstration changes your lab, so harnesses ask for your consent first (the tools are marked destructive). After
one, the lesson continues from the changed configuration. To keep the record honest:

- Every check of that task counts all its hints as revealed.
- Checks of that task that newly pass are recorded **assisted**, not as your own work. Marking is per task, not per
  check touched, because over-marking is the honest direction.
- `mira course redo <task>` rewinds the lab to the start of that task and clears its assisted and replayed marks, so
  you can earn them yourself.

## Course progress

Progress is a local file, `$MIRA_HOME/progress.json`: per lab and per check, when it passed, by whom
(`learner`, `assisted` or `replayed`), hints used and time active. It survives stop, reset and upgrades. There are
no accounts and no sync. Labs may list recommended predecessors; this is advisory and nothing is ever blocked.

```sh
mira course                      # text map and status (also: --json)
mira course resume [lab]         # continue where you stopped
mira course redo <task>          # restart a task from its beginning
mira course export [--format md|json]   # summary to hand to an instructor
mira course forget [lab]         # delete progress (asks first)
```

`mira lab panel` has a **Course** view with the curriculum map, whether or not a lab is running.

### Pause and resume

Pause with `mira lab stop`; progress is already saved. Resume with `mira course resume [lab]` (default: your most
recent in-progress lab), from the panel, or by asking the assistant.

Resume starts the lab fresh and fast-forwards: it replays the solution steps of the tasks you finished, then runs
their checks. Checks you had passed keep their mark; any that pass only now are recorded `replayed`, never
`learner`. If a replayed check fails, resume stops there and says which one.

The contract to know: resume restores an **equivalent** state built from the solution's configuration, not from your
own commands. Work in the unfinished task is lost, and that task restarts from its beginning. `mira lab stop` tells
you when a task is unfinished.

## Privacy

- The project supplies no AI and sends nothing anywhere. `mira mcp` talks only to your harness over stdio.
- Your harness and its model provider see the conversation and whatever the tools return: lab state, check
  results, counters, configs and metrics from your lab. Read their privacy terms; choose a harness accordingly.
- Progress stays in `$MIRA_HOME/progress.json` on your machine. `mira course export` writes only what is in that
  file.
