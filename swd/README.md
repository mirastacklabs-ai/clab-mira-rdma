# swd

Cargo workspace for the switch daemon (spec: [docs/specs/p2-switch-v1.md](../docs/specs/p2-switch-v1.md)).
Everything builds in containers: run `make` from the repo root.

| Crate | Role | License |
|---|---|---|
| `swd-config`, `swd-qos`, `swd-fib` | pure libraries (config schema, QoS logic, FIB) | Apache-2.0 |
| `mira-swd`, `mira-cli` | daemon and CLI | Apache-2.0 |
| `swd-ebpf` | XDP program (`aya-ebpf`), own workspace, `bpfel-unknown-none` | GPL-2.0 |

## Build

- `make rust-lint rust-test`: stable Rust only (`RUST_IMAGE`). No nightly, no `bpf-linker`, no eBPF object needed.
- `make dev-image-rust-bpf`, then `make swd-build`: in `mira-dev-rust-bpf:local` (pinned stable, nightly with
  `rust-src`, `bpf-linker`), builds `swd-ebpf` with nightly `build-std=core`, copies the object to
  `swd/target/swd-xdp.o`, then builds the release binaries for the local arch into `swd/target/release/`.

## How the XDP object is embedded

`mira-swd/build.rs` copies the file named by `SWD_EBPF_OBJ` into `OUT_DIR` and `include_bytes!`s it. If the variable
is unset (unit tests, clippy, CI), it embeds an empty placeholder and `mira-swd` exits with
"no XDP object embedded". `make swd-build` sets it, so the object and daemon are always built together.

`mira-swd check` loads the object into the kernel; `mira-swd attach <iface>` attaches it (needs root and a lab VM).
