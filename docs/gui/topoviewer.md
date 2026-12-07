# Open a lab in TopoViewer

TopoViewer is the Containerlab topology editor and viewer. Each mira lab ships positions and groups for it, so a lab
opens as a tidy spine/leaf/host drawing. TopoViewer draws the topology only. Live numbers are in Grafana
(see [below](#live-data-lives-in-grafana)).

## Install

TopoViewer comes in three forms. Pick one; see the [Containerlab GUI manual](https://containerlab.dev/manual/gui/)
for install steps:

- the **VS Code extension** (Containerlab),
- the **desktop app**,
- the **web app**.

## Point it at a lab

`mira lab start <id>` runs the lab inside the Colima lab VM, and extracts the lab files on the Mac to:

```text
~/.mira/labs/<context>-<hash>/<name>/
```

`<context>` is the Docker context (`colima-mira` or `colima-mira-amd64`) and `<hash>` is a short suffix mira adds.
`<name>` is the lab name. Run `ls ~/.mira/labs/` to see the exact directory. If you set `$MIRA_HOME`, replace `~/.mira`
with it. The directory holds the topology (`<lab>.clab.yml`) and its `<lab>.clab.yml.annotations.json`.

- **VS Code:** open that directory as a folder (or the `.clab.yml` file) and open it in TopoViewer from the
  Containerlab view. For a running lab, select the Docker context of the VM so the extension talks to its Docker.
- **Desktop and web:** run the app's API server where Containerlab runs and point the app at it. Because the lab runs
  in the VM, use the VM's address, or open the extracted files as a topology file.

TopoViewer opens the file read from disk. A running lab shows its nodes; stopping the lab does not change the file.
Don't edit the files in the extracted directory: `mira lab start` replaces them.

## Import the node templates

Templates let you drag a mira host or switch onto the canvas with the right image and `eth1`, `eth2`, ... interface
names.

1. Unlock the canvas and open the Palette.
2. Next to **Add** under Node Templates, choose **Import templates**.
3. Pick [`gui/topoviewer/mira-node-templates.json`](https://github.com/mirastacklabs-ai/clab-mira-rdma/blob/main/gui/topoviewer/mira-node-templates.json).

In VS Code you can instead copy the entries into the `containerlab.editor.customNodes` setting. The file has four
templates: Mira host, Mira switch, VictoriaMetrics and Grafana.

## What the annotations give

Each lab's `.annotations.json` stores a position for every node and a group per node (`switches`, `hosts`), plus an
icon (`leaf`, `server`). TopoViewer reads it, so nodes keep a fixed layout instead of being scattered.
The same positions are used for the Grafana Topology dashboard.

## Live data lives in Grafana

TopoViewer shows structure, not traffic. Link utilisation and the PFC, ECN and CNP badges are in the **Topology**
dashboard in Grafana. See [Grafana dashboards](grafana.md).

We asked upstream whether TopoViewer could take an external metrics feed for link styling
([containerlab-app#178](https://github.com/srl-labs/containerlab-app/issues/178),
[containerlab#3674](https://github.com/srl-labs/containerlab/issues/3674)). The labs do not depend on the answer.
