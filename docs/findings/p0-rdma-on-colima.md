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

- ~~Why rxe drops data~~: resolved. rxe hardcodes `init_net` before 7.1 (`rxe_net.c` route lookup and UDP socket).
- ~~Whether a newer kernel adds rxe netns support~~: resolved. It landed in 7.1; see the update below.

## Update: mainline 7.3.6 (same day) — rxe works

Kernel `7.3.6-070306-generic` from kernel.ubuntu.com/mainline (arm64 build status 0). It contains the upstream
rxe netns commits. It does **not** contain fix `4af07308d822` (KASAN use-after-free in the IPv6 route lookup
when `rdma link del` races with traffic), which lands in 7.4.

| Test (shared netns, user bridge) | Result |
|---|---|
| rxe `ib_write_bw -R` / `-x 1` (IPv4 RoCEv2 GID = index 1) | 542 / 543 MB/s |
| rxe `ib_send_lat -R`, 2 B | 7.37 us avg, 2.71 us min, 12.5 us p99 |
| rxe `rping` | OK |
| rxe, two pairs at once (a->c, b->c) | 356 + 354 MB/s |
| siw regression `ib_write_bw -R` | 1076 MB/s |
| 5 create/traffic/delete cycles plus ungraceful `docker rm -f` mid-traffic | clean: no devices, no 4791 sockets, no WARN/BUG/KASAN in dmesg |
| `exclusive` netns mode | still no: the device lands in init netns |

- Each container netns gets its own `0.0.0.0:4791` / `[::]:4791` socket, and init netns has none.
- rxe devices are removed automatically when their netns is destroyed.
- Doctor probe: after `modprobe rdma_rxe`, the symbols `rxe_ns_init` and `rxe_ns_pernet_sk4` are in `/proc/kallsyms`.
- **Install gotchas** (found on a fresh VM, fixed in `vm/colima/mira-vm.sh`):
  - **The image postinst fails, and it is not harmless.** The mainline image postinst calls
    `run-parts` with two directories, which Ubuntu 24.04's `run-parts` rejects (`missing operand`). The package
    stays half-configured (`iF`), apt fails on every later run (including Lima's boot-time cloud-init), and the
    kernel hooks never run. Fix: patch that call to `/etc/kernel/postinst.d` only, then `dpkg --configure -a`.
  - **`linux-modules` depends on `wireless-regdb`.** That package is absent on a fresh Colima image, so plain
    `dpkg -i` leaves modules unconfigured with no `modules.dep`. The kernel then boots unable to load any module:
    no docker, no virtiofs home mount. Fix: install the debs with `apt-get install -f ./…deb`, and refuse to reboot
    until both packages are `install ok installed` and `modules.dep` exists.
  - **Colima's image boots without an initrd.** It uses `root=PARTUUID`, and `initramfs-tools` isn't installed.
    7.3.6 has virtio-blk, virtio-pci and ext4 built in (`=y`), so it boots the same way.
  - Download 326 MB in about 4.5 min on a good link, restart about 30 s.
- **Fresh-VM validation (4 CPU, 8 GiB):** `mira-vm.sh up`, then a re-run (a 2 s no-op), a reboot (modules auto-load,
  systemd `running`, apt healthy), then `make smoke-p0`: rxe 1263 MB/s, siw 3177 MB/s. The first fresh attempt
  hit both bugs above; the recovery path (`up` repairs a half-installed state) was exercised too.
- Not tested: IPv6 RoCE, multi-homed routing, the 4af07308d822 race.

**Decision:** pin the mira VM to mainline **7.3.6** now, IPv4 RoCE only. Move to **7.4.y stable** when it ships
(it carries 4af07308d822). Linux hosts need >= 7.1 for rxe labs.
