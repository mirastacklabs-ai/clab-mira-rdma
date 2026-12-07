# Install

The labs need a Linux kernel with soft-RDMA that works across network namespaces (rxe: kernel 7.1 or newer). Pick the
path for your machine:

| You have | Read |
|---|---|
| macOS on Apple Silicon | [macOS (Colima VMs)](macos.md) |
| Linux (amd64 or arm64) | [Linux (native)](linux.md) |
| Windows | Not supported. |

Whatever the platform, you install two things: the lab host (a VM or your own Linux) and the `mira` command. The
[quick path](../getting-started.md) shows the whole sequence on one page, including how to download and verify a
prebuilt `mira`. When something fails, see [Troubleshooting](../troubleshooting.md); version pins are in
[Compatibility](../compatibility.md).
