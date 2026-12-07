# Releasing (maintainers)

1. Merge everything to `main`. Tag a commit that is on `main`: `git tag -s vX.Y.Z[-rc.N]` and push the tag.
   `release.yml` refuses a tag whose commit is not an ancestor of `origin/main`. A repository tag ruleset
   (restrict who can create `v*` tags, block updates and deletions) is the other half of this guard; it is a repo
   setting, not code.
2. Three workflows start on the tag, independently:
   - `release.yml`: tests, goreleaser (3 archives, SPDX SBOMs, `checksums.txt`), keyless cosign signature, then a
     self-check that runs the documented `cosign verify-blob` and `sha256sum -c`. The GitHub release is a **draft**.
   - `image.yml`: builds and signs the `mira-host` / `mira-switch` / `mira-ibsim` images (tags `X.Y.Z`, `X.Y`, `latest`).
   - `docs.yml`: builds the docs with `--strict` and publishes them with mike to the `gh-pages` branch as version `X.Y`
     with the alias `latest` (`v1.0.0-rc.1` becomes `1.0`), and keeps `latest` as the default version of the site.
3. `mira` pulls the images tagged with its own version, so a release whose images are missing is broken. **Publish the
   draft only after `image.yml` is green for the tag.** Prereleases (`-rc`, `-alpha`, `-beta`) are marked automatically.
4. Dry run without signing or publishing: `make release-snapshot` (output in `dist/`, then `rm -rf dist`).
   `make third-party-notices` regenerates `THIRD_PARTY_NOTICES`; rerun it when Go dependencies change.

Users verify downloads as described in [Getting started](getting-started.md#install-a-prebuilt-mira).

## Docs site (mike, GitHub Pages)

- **Pages source must be the `gh-pages` branch (one-time repo setting):** Settings, Pages, Source "Deploy from a branch",
  branch `gh-pages`, folder `/ (root)`. The branch does not exist before the first `docs.yml` run; run the workflow
  once, then set the source. The site is at <https://mirastacklabs-ai.github.io/clab-mira-rdma/>.
- `docs.yml` has `contents: write` only in its deploy job. Checkout stores no credentials; the token is passed to
  the single `git push origin gh-pages` explicitly. A failed build job stops the deploy.
- Republish a version by hand: Actions, docs, Run workflow, on the tag (or on `main` with the `version` input `X.Y`).
- Dry run, no push, into a throwaway clone (needs only Docker; under Colima put the clone below your home directory):

  ```sh
  make docs-image
  git clone --no-local . ~/docs-dry && cd ~/docs-dry
  git config user.name dry && git config user.email dry@example.invalid
  docker run --rm --user "$(id -u):$(id -g)" -e HOME=/tmp -v "$PWD":/docs -w /docs --entrypoint mike \
    mira-dev-docs:local deploy --update-aliases 1.0 latest
  git show gh-pages:versions.json
  ```

- `make docs-ref` regenerates `docs/reference/cli.md` from the `mira` command tree; commit the result when commands or
  flags change.
