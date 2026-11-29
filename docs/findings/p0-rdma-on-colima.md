# P0 finding: RDMA in containers on a Colima VM (macOS, Apple Silicon)

Date: 2026-11-29. Host: M5 Max, Colima 0.10.3, profile `mira` (vz, aarch64, 8 CPU, 16 GiB, 60 GiB disk).

## Result

| Kernel | Device | netns mode | Device created | Traffic | Numbers |
|---|---|---|---|---|---|
| 6.8.0-117 (Ubuntu 24.04 stock) | rxe | shared | yes | **no** | `ib_write_bw` / `ib_send_lat` / `rping` hang after handshake |
| 6.8.0-117 | siw | shared | yes | **yes** | `ib_write_bw -R` 64 KiB: 1058.85 MB/s; `ib_send_lat -R` 2 B: 2.14 us avg |
| 7.0.0-44 (24.04 HWE) | rxe | shared | yes | **no** | same hang |
| 7.0.0-44 | siw | shared | yes | **yes** | 1043.72 MB/s; 2.82 us avg |
| 6.8 and 7.0 | rxe, siw | exclusive | in init netns only | no | `rdma dev set <dev> netns` returns EOPNOTSUPP |

Two containers on a Docker user bridge (veth). Containerlab 0.83.0 runs in the VM via `ghcr.io/srl-labs/clab`.

**rxe (RoCEv2) does not work across container network namespaces on 6.8 or 7.0. siw (iWARP) does.**
Suspected cause (not yet proven by packet capture): rxe's UDP/4791 tunnel socket lives in `init_net`
(`ss -uanp` shows `0.0.0.0:4791`), and neither kernel has rxe netns symbols. Upstream status is being researched.

## Operational facts for images and labs

- **6.8 kernel:** rxe and siw ship in `linux-modules-extra-$(uname -r)`. **7.0 HWE kernel:** they ship in
  `linux-modules-<ver>`, with no extra package. Load the modules with `modprobe rdma_ucm` and
  `modprobe siw` (one module per call).
- **Keep netns mode `shared` (the default).** Every container sees every RDMA device, so device names must be
  globally unique (`siw-<node>`). A duplicate name fails with a misleading "Too many open files in system" (-23).
- **`exclusive` mode is a dead end on both kernels.** Switching to it requires no non-init netns to exist, and
  devices still land in init netns.
- **Privileged containers snapshot `/dev` at start.** Create `/dev/infiniband/uverbs*` (from
  `/sys/class/infiniband_verbs/*/dev`) and `rdma_cm` (`c 10 <minor from /sys/class/misc/rdma_cm/dev>`) after
  creating the device. `mira-host` init must do this.
- **siw with more than one device visible:** wildcard `rdma_listen` fails (`cma_listen_on_dev -98`).
  Always bind: `ib_write_bw --bind_source_ip=<ip>`, `rping -a <ip>`.
- **`colima start/restart -p mira` switches the user's active docker context to `colima-mira`.** Tooling must
  run `docker context use <previous>` afterwards, or always pass `--context`.
- **Timings:** VM first start about 21 s. Restart about 25 s. The HWE kernel download took about 15 min on a
  slow mirror. The VM root filesystem is only 19 GB of the 60 GB disk, with 4 GB used.
- dmesg `iwpm_register_pid: Unable to send a nlmsg` is harmless.

## Open

- Why rxe drops data (capture on veth and in init netns).
- Whether a kernel newer than 7.0 (or an upstream patch series) adds rxe netns support, which decides between
  a DKMS rxe backport and per-host microVMs.
