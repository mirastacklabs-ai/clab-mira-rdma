# Releasing (maintainers)

<picture><source media="(prefers-color-scheme: dark)" srcset="diagrams/release-pipeline.dark.svg"><img alt="Isometric diagram of the release pipeline: a v* tag on main starts image.yml (signed multi-arch images to GHCR), release.yml (goreleaser archives, SBOMs, keyless cosign, a draft release) and docs.yml (strict docs build, GitHub wiki), with an ancestry guard on release and docs, and a maintainer who publishes the draft once the images are green." src="diagrams/release-pipeline.svg"></picture>

1. Merge everything to `main`. Tag a commit that is on `main`: `git tag -s vX.Y.Z[-rc.N]` and push the tag.
   `release.yml` refuses a tag whose commit is not an ancestor of `origin/main`. A repository tag ruleset
   (restrict who can create `v*` tags, block updates and deletions) is the other half of this guard; it is a repo
   setting, not code.
2. Three workflows start on the tag, independently:
   - `release.yml`: tests, goreleaser (3 archives, SPDX SBOMs, `checksums.txt`), keyless cosign signature, then a
     self-check that runs the documented `cosign verify-blob` and `sha256sum -c`. The GitHub release is a **draft**.
   - `image.yml`: builds and signs the `mira-host` / `mira-switch` / `mira-ibsim` images (tags `X.Y.Z`, `X.Y`, `latest`).
   - `docs.yml`: builds the docs with `--strict`, generates the wiki pages from `docs/` and publishes them to the
     GitHub wiki (see "Docs (GitHub wiki)" below).
3. `mira` pulls the images tagged with its own version, so a release whose images are missing is broken. **Publish the
   draft only after `image.yml` is green for the tag.** Prereleases (`-rc`, `-alpha`, `-beta`) are marked automatically.
4. Dry run without signing or publishing: `make release-snapshot` (output in `dist/`, then `rm -rf dist`).
   `make third-party-notices` regenerates `THIRD_PARTY_NOTICES`; rerun it when Go dependencies change.

Users verify downloads as described in [Getting started](getting-started.md#install-a-prebuilt-mira).

## Docs (GitHub wiki)

The public docs are generated from `docs/` (the single source) into the GitHub wiki: `tools/wiki/build_wiki.py` turns the
`mkdocs.yml` nav into wiki pages (admonitions become GitHub alerts, includes are resolved, links point at wiki pages or
at repository files on `main`), plus `_Sidebar` and `_Footer`. Never edit the wiki by hand: the next publish replaces it.

- **One-time:** the wiki repo does not exist until the first page does. Create any first page in the repo's Wiki tab (UI),
  then run the workflow. `docs.yml` fails with that reminder while the wiki repo is missing.
- `docs.yml` runs on a `v*` tag (and by hand). Its build job requires the commit to be on `main`, runs
  `make docs-build` (`mkdocs build --strict`, the link and format check) and `make wiki-test wiki`, which fails on a
  broken include, link, anchor or image. Its publish job has `contents: write`; checkout stores no credentials, and
  the token is passed explicitly to the clone and the single `git push` of the wiki repo. It replaces the whole wiki
  content, so removed pages disappear.
- Republish by hand: Actions, docs, Run workflow, on the tag (or on `main`).
- Local preview, no push: `make wiki` writes `wiki/` (then `rm -rf wiki`). `make docs-serve` previews the mkdocs site.
- Page names (flat): `Home`, the nav title with spaces as `-` (`Getting-started`, `Troubleshooting`), section index pages
  named after the section (`Install`, `Labs`, `Reference`), and a prefix per section: `Install-`, `Lab-`
  (`Lab-M6-AI-fabric-design`), `GUI-`, `Ref-`.

- `make docs-ref` regenerates `docs/reference/cli.md` from the `mira` command tree; commit the result when commands or
  flags change.
