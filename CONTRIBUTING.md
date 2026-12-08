# Contributing

Thanks for helping. The project is pre-release (phase P0); read the [engineering plan](docs/plan.md)
before design work, and open an issue before large changes.

## Containers only

Install nothing on your host except Docker. Builds, tests, linters and the docs preview all run in
pinned containers through `make`:

| Target | What it does |
|---|---|
| `make help` | list all targets |
| `make lint` | markdown, Dockerfile and shell linters |
| `make go-test` / `make go-lint` / `make go-build` | Go CLI in `cli/` |
| `make rust-test` / `make rust-lint` | Rust data plane in `swd/` |
| `make docs-serve` / `make docs-build` | docs preview and strict build |
| `make wiki-test` / `make wiki` | wiki generator tests, and wiki pages from `docs/` into `wiki/` |

`make clean-cache` removes the named Docker cache volumes (Go, Cargo, rustup).

Override the Docker command with `make DOCKER="docker --context <name>" <target>`.

## Git hooks

`make hooks` enables the repo hooks (`git config core.hooksPath .githooks`). The `pre-push` hook runs
`make smoke-all` (the lab smoke test on the arm64 and emulated amd64 Colima VMs) when a push changes
`images/`, `labs/`, `vm/` or `cli/`, and blocks the push if it fails. Skip it with `git push --no-verify`.

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/diagrams/push-gate.dark.svg"><img alt="Isometric diagram of the push gate: the pre-push hook and path filter run smoke-all on both lab VMs only for lab-affecting pushes." src="docs/diagrams/push-gate.svg"></picture>

*Docs-only pushes skip the lab; lab-affecting pushes must pass `make smoke-all`.*

## Container images

CI (`.github/workflows/image.yml`) builds `mira-host` natively on amd64 and arm64 and merges the results into
one multi-arch manifest. Pull requests only build. Images are published to both registries:

- `ghcr.io/mirastacklabs-ai/mira-host`
- `docker.io/mirastack/mira-host` (skipped with a warning if the Docker Hub secrets are unset)

Build jobs push to GHCR only. After the GHCR manifest is created and signed, the merge job copies it to
Docker Hub and signs that too. If the Docker Hub step fails, GHCR stays published and the run fails last.

| Trigger | Tags |
|---|---|
| push to `main` | `edge`, `sha-<short>` |
| tag `vX.Y.Z` | `X.Y.Z`, `X.Y`, `latest` |

Every manifest is signed with cosign (keyless, GitHub OIDC) and carries SBOM and provenance attestations.
Verify a signature:

```sh
cosign verify ghcr.io/mirastacklabs-ai/mira-host:edge \
  --certificate-identity-regexp '^https://github.com/mirastacklabs-ai/clab-mira-rdma/\.github/workflows/image\.yml@' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
```

Verification needs **cosign v3 or newer**: v3 stores signatures in the new bundle format, so cosign v2 reports "no signatures found". For example: `docker run --rm ghcr.io/sigstore/cosign/cosign:latest verify ...`.

`make image-push TAG=0.1.0-dev1` pushes a multi-arch image from your machine (needs `docker login` for both
registries; QEMU binfmt is installed inside the Docker VM). It refuses an empty `TAG`, `edge` and `latest`.

## Releases

Pushing a `vX.Y.Z[-rc.N]` tag runs `release.yml` (prebuilt `mira` binaries) and `image.yml` (container images). The
GitHub release is created as a **draft**: publish it only after `image.yml` is green for the same tag. See
[docs/release.md](docs/release.md).

## Pull requests

- Keep PRs small and focused; one change per PR. Branch off `main`.
- Tests and `make lint` must pass. Update docs and lab notes with the change.
- Every lab ships a solution, automated checks, and a "what is real vs modelled" note. Never claim
  fidelity the simulation does not have.
- No vendor trademarks in names, commands or output; keep content vendor-neutral.

## Sign-off (DCO)

Contributions are made under the [Developer Certificate of Origin](https://developercertificate.org/).
Sign every commit to certify you have the right to submit it:

```sh
git commit -s -m "your message"
```

This adds a `Signed-off-by: Your Name <you@example.com>` trailer using your git identity.

## License headers

Every source file starts with an SPDX identifier, using the comment style of the language:

- Apache-2.0 (default): `// SPDX-License-Identifier: Apache-2.0`
- GPL-2.0 for `rp/` eBPF programs, `kernel/` and the ns-3 port: `// SPDX-License-Identifier: GPL-2.0-only`

See plan section 11 for the licensing split. Use `#` comments in shell, Python, YAML and Dockerfiles.

## Conduct and security

Participation is governed by the [Code of Conduct](CODE_OF_CONDUCT.md). Report vulnerabilities as
described in [SECURITY.md](SECURITY.md), not in public issues.
