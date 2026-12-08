# Compatibility

What the platform is built and tested against. Pins live in the repository (`Makefile`, `cli/internal/runner`,
`vm/colima/mira-vm.sh`, image Dockerfiles); this page is the summary.

## Platforms

| Platform | Support |
|---|---|
| macOS on Apple Silicon (Colima VMs) | Supported. arm64 VM (native) and optional amd64 VM (QEMU). |
| Linux amd64 and arm64 (native Docker) | Supported, kernel 7.1 or newer for rxe. |
| Windows | Not supported. |

Prebuilt `mira` binaries: `darwin_arm64`, `linux_amd64`, `linux_arm64`. Every lab is verified on both an arm64 and an
amd64 lab VM before a release.

## Kernel

| Kernel | Use |
|---|---|
| **7.3.6 (mainline, pinned)** | Used by the `mira` and `mira-amd64` lab VMs. This is the tested kernel. |
| **7.1 or newer** | Required for rxe (RoCEv2) across container network namespaces. |
| 6.8 or newer | siw (iWARP) works in containers; rxe does not. Most labs need rxe. |

Needed kernel features: `CONFIG_BPF_SYSCALL`, `CONFIG_XDP_SOCKETS` and bpffs. Modules: `rdma_rxe`, `siw`, `rdma_ucm`,
`sch_netem`, `sch_tbf`. The pinned 7.3.6 kernel lacks the fix `4af07308d822` (an rxe use-after-free when
`rdma link del` races with traffic), which lands in 7.4.
`mira doctor` checks the kernel version, modules, rxe network-namespace support, AF_XDP and eBPF. See
[Install](install/index.md).

## Containerlab

| Component | Version |
|---|---|
| Containerlab | **0.83.0**, run by `mira` as the container `ghcr.io/srl-labs/clab:0.83.0` (override with `MIRA_CLAB_IMAGE`) |

## Images

Published to `ghcr.io/mirastacklabs-ai/<image>`, signed. A release `vX.Y.Z` publishes the tags `X.Y.Z`, `X.Y` and
`latest`; `mira` pulls the image tagged with its own version.

| Image | Contents |
|---|---|
| `mira-host` | Ubuntu 26.04, rdma-core, perftest 26.04.17 (built from the upstream tag), rxe and siw tooling, `mira-pfcd`, `mira-rpd`, `mira-dcb`, `mira-dcqcn`, `mira-traffic`, `mira-host-exporter` |
| `mira-switch` | Ubuntu 26.04, `mira-swd` (Rust, AF_XDP), `mira-cli`, FRR (optional, `MIRA_FRR=1`) |
| `mira-ibsim` | Ubuntu 26.04, `ibsim`, OpenSM 3.3, `infiniband-diags`, `mira-ibsim-ctl`, `mira-sm` |

Images are published for linux/amd64 and linux/arm64.

## Build toolchain

Everything builds in containers; nothing is installed on your machine.

| Tool | Version |
|---|---|
| Go (`mira`) | 1.26.11 |
| Rust (`mira-swd`, `mira-cli`) | 1.100.0 |
| MkDocs Material | 9.7.7 (strict link and format check; the wiki generator uses its Python 3) |

## Documentation versions

The docs are published to the [GitHub wiki](https://github.com/mirastacklabs-ai/clab-mira-rdma/wiki) on each release tag, so the wiki always shows the newest release. Older versions are the `docs/` folder at their tag.
