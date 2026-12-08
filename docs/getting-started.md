# Getting started

## Prerequisites

- **macOS on Apple Silicon:** [Colima](https://github.com/abiosoft/colima) and the Docker CLI. The lab VM
  (a Linux 7.3.6 kernel with the RDMA modules) is created by a script in this repo; nothing else is installed on the Mac.
- **Linux:** a kernel 7.1 or newer with `rdma_rxe` (soft-RoCE) and `siw`, plus Docker. Older kernels cannot run
  rxe inside container network namespaces.
- Windows is not supported.

This page is the quick path. The [Install](install/index.md) pages have the details for each platform, and
[Troubleshooting](troubleshooting.md) covers common failures.

## 1. Create the lab VM (macOS)

```sh
vm/colima/mira-vm.sh up        # arm64 VM, profile "mira"
MIRA_ARCH=x86_64 vm/colima/mira-vm.sh up   # optional: amd64 VM (QEMU), profile "mira-amd64"
```

On Linux skip this step; labs run on your own Docker.

## 2. Get `mira`

### Install a prebuilt `mira`

Each tagged release on GitHub has `mira` archives for macOS Apple Silicon (`darwin_arm64`), Linux amd64 and Linux arm64,
plus `checksums.txt`, its signature bundle and an SBOM per archive. Download the ones for your platform from the
[releases page](https://github.com/mirastacklabs-ai/clab-mira-rdma/releases), then verify before you unpack. Set `TAG` and
`ARCHIVE` first (the examples below are for `v1.0.0-rc.1` on macOS). Verification needs **cosign v3 or newer**: the
release is signed with cosign v3, which writes the new Sigstore bundle format that cosign v2 does not read. The block
stops at the first failure (`set -e`); run it in a subshell or script so a failure does not close your terminal.

```sh
set -euo pipefail
TAG=v1.0.0-rc.1                                  # the release tag
ARCHIVE=mira_1.0.0-rc.1_darwin_arm64.tar.gz      # the archive for your platform

# 1. The checksums file was signed by this repository's release workflow for exactly this tag (keyless, GitHub OIDC)
cosign verify-blob \
  --bundle checksums.txt.sigstore.json \
  --certificate-identity "https://github.com/mirastacklabs-ai/clab-mira-rdma/.github/workflows/release.yml@refs/tags/$TAG" \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  checksums.txt

# 2. The archive matches the signed checksums (macOS: shasum -a 256 -c; Linux: sha256sum -c)
grep " $ARCHIVE\$" checksums.txt | shasum -a 256 -c -

# 3. Unpack and put it on PATH
tar xzf "$ARCHIVE" mira
sudo install -m 0755 mira /usr/local/bin/mira
mira version
```

On macOS, a browser download may carry the quarantine flag; clear it with `xattr -d com.apple.quarantine mira`
(not needed for `curl` downloads). The archive also holds `LICENSE` and `README.md`.

### Build from source

To build from a clone instead, the build runs in a container:

```sh
make DOCKER="docker --context colima" go-build   # writes cli/bin/mira-<os>-<arch>
```

Use the binary for your machine, for example `cli/bin/mira-darwin-arm64` or `cli/bin/mira-linux-amd64`.
The examples below call it `mira`.

On macOS `mira` talks to the `colima-mira` Docker context by default (`colima-mira-amd64` with
`MIRA_ARCH=x86_64`). Override it with `--context` or `MIRA_DOCKER_CONTEXT`.

## 3. Check the host (Linux)

```sh
mira doctor
```

It reports missing kernel modules or settings. On macOS the VM script has already set these up.

## 4. Run a lab

```sh
mira lab list            # available labs
mira lab start m0        # deploy the lab and wait until it is ready
mira lab status          # active lab and its containers
mira lab check           # run the automatic checks
mira lab hint            # reveal the next hint for the first failing check
mira lab reset           # redeploy the lab from scratch
mira lab solution        # print the worked solution
mira lab stop            # destroy the lab
```

Only one lab is active per Docker context. The lab text, with the tasks, is in the [lab pages](labs/index.md).

**See it live.** `mira lab start` also starts VictoriaMetrics and Grafana and prints the Grafana URL (port 13000 on the
arm64 VM, 13001 on amd64). Open its Topology dashboard to watch link load, PFC, ECN and drops, or run `mira lab panel`
for tasks, checks and the overlay in one page. See [Telemetry and dashboards](gui/grafana.md); `--no-telemetry` turns it off.

**Learn with a tutor.** If you use an MCP-capable AI assistant, `mira mcp` can turn it into a lab instructor that follows
your progress. See [Learn with your own AI tutor](tutor.md).

## 5. Work inside the nodes

Open a shell in a lab node with `docker exec`. On macOS use the VM context:

```sh
docker --context colima-mira exec -it clab-mira-m0-rdma-basics-h1 bash
```

On Linux drop `--context`. Node names follow `clab-mira-<lab-id>-<node>`.

## 6. Tear down

```sh
mira lab stop
docker --context colima-mira ps     # confirm no clab-* containers remain
vm/colima/mira-vm.sh down           # stop the lab VM when you are done
```
