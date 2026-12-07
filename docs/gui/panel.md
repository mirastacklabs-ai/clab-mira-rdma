# Lab panel

`mira lab panel` opens a local web page next to your lab: the task list with check status, a Run button and hints,
and the live Topology view.

```sh
mira lab panel                 # serves 127.0.0.1:13100 and opens the browser
mira lab panel --port 13200    # another port (must be 1024 or higher)
mira lab panel --no-open       # print the URL only
mira lab panel --context colima-mira-amd64   # a specific Docker context
```

## What it shows

- The lab title and the README text of each task.
- Every check with its last result (`pass`, `fail` or `unknown`) and the reason when it fails. The current task is the
  first one with a check that is not passing.
- **Run checks** runs the same checks as `mira lab check`. **Hint** reveals the next hint of a failing check, with the
  same progressive hints and the same counter as `mira lab hint`.
- The Topology dashboard embedded below the tasks (see [Telemetry and dashboards](grafana.md)). A lab started with
  `--no-telemetry` shows how to start one with it instead.

Results are those of the last run only. Cancelled or errored runs are not recorded. The panel never shows solutions;
`mira lab solution` stays a deliberate CLI step.

## `mira lab status --json`

The panel reads the same document as `mira lab status --json` (and `GET /api/status`):

| Field | Meaning |
|---|---|
| `lab`, `title`, `name` | lab id, title and containerlab name |
| `context`, `started` | Docker context and start time |
| `telemetry`, `grafana_url` | whether telemetry nodes run, and where Grafana is |
| `current_task` | id of the first task with a check not passing, empty when all pass |
| `tasks[]` | `id`, `title`, `readme`, `checks[]` |
| `checks[]` | `id`, `desc`, `result` (`pass`/`fail`/`unknown`), `reason`, `time`, `hints` (revealed), `hints_total` |

## Security model

The panel binds to `127.0.0.1` only and checks the `Host` and `Origin` headers of every request (a guard against
DNS rebinding and other web pages). It assumes a single-user machine: any local process can reach it, and it can run
the lab's checks.
