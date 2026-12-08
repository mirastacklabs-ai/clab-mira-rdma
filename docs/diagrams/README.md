# Diagrams

Animated isometric diagrams, generated from the `*.cosmo.json` specs in this folder. Edit the spec, never the SVG.

| Diagram | Spec | Used in |
|---|---|---|
| Platform architecture | `architecture.cosmo.json` | README, docs index, plan section 3 |
| P0 smoke lab | `p0-smoke.cosmo.json` | `labs/p0-smoke/README.md` |
| Mac lab VMs | `lab-vms.cosmo.json` | `vm/colima/README.md` |
| rxe network namespaces | `rxe-netns.cosmo.json` | `docs/findings/p0-rdma-on-colima.md` |
| Push gate | `push-gate.cosmo.json` | `CONTRIBUTING.md` |
| mira-switch data plane | `switch-dataplane.cosmo.json` | `docs/reference/mira-cli.md` |
| DCQCN loop | `dcqcn-loop.cosmo.json` | `labs/m5-ecn-dcqcn/README.md` |
| M6 AI fabric | `m6-fabric.cosmo.json` | `labs/m6-ai-fabric-design/README.md` |
| M9 InfiniBand (ibsim) | `m9-ibsim.cosmo.json` | `labs/m9-infiniband-mgmt/README.md` |
| Release pipeline | `release-pipeline.cosmo.json` | `docs/release.md` |

Each spec has an animated light build (`<name>.svg`), an animated dark build (`<name>.dark.svg`) and a
static first frame (`<name>.static.svg`). The architecture diagram also has `architecture.png` (social
preview) and one SVG per step: [step 1](architecture.steps/step-01.svg),
[step 2](architecture.steps/step-02.svg), [step 3](architecture.steps/step-03.svg),
[step 4](architecture.steps/step-04.svg).

## Rebuild

Node is not needed on the host. Run from the repo root, with the PlatformCosmo plugin path in `P`:

```sh
P=~/.claude/plugins/cache/platformcosmo/platformcosmo/0.1.2
pc() { docker --context colima run --rm -u "$(id -u):$(id -g)" -e HOME=/tmp -v "$P":/pc:ro -v "$PWD":/w -w /w node:22 node /pc/bin/pcosmo.mjs "$@"; }
n=architecture
pc validate docs/diagrams/$n.cosmo.json
pc build docs/diagrams/$n.cosmo.json --static
pc build docs/diagrams/$n.cosmo.json --theme dark --name $n.dark
pc build docs/diagrams/architecture.cosmo.json --png --scale 2 --steps --no-animated   # architecture only
```

All components in the diagrams are built. The architecture diagram's metric values come from the g3 incast reference
run on arm64 (`validation/golden/reference/g3-aarch64.txt`, 1 Gb/s sim = 400G real): sim numbers, not real-hardware
numbers. Update them when that reference is re-recorded.

Some nodes use bundled `lucide` icons. Add `--packs-dir <icons dir>` to `validate` and `build` to render
them; without installed packs the container command above falls back to the plain `type` glyphs.
