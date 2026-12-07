# Releasing (maintainers)

1. Merge everything to `main`. Tag a commit that is on `main`: `git tag -s vX.Y.Z[-rc.N]` and push the tag.
   `release.yml` refuses a tag whose commit is not an ancestor of `origin/main`. A repository tag ruleset
   (restrict who can create `v*` tags, block updates and deletions) is the other half of this guard; it is a repo
   setting, not code.
2. Two workflows start on the tag, independently:
   - `release.yml`: tests, goreleaser (3 archives, SPDX SBOMs, `checksums.txt`), keyless cosign signature, then a
     self-check that runs the documented `cosign verify-blob` and `sha256sum -c`. The GitHub release is a **draft**.
   - `image.yml`: builds and signs the `mira-host` / `mira-switch` images (tags `X.Y.Z`, `X.Y`, `latest`).
3. `mira` pulls the images tagged with its own version, so a release whose images are missing is broken. **Publish the
   draft only after `image.yml` is green for the tag.** Prereleases (`-rc`, `-alpha`, `-beta`) are marked automatically.
4. Dry run without signing or publishing: `make release-snapshot` (output in `dist/`, then `rm -rf dist`).
   `make third-party-notices` regenerates `THIRD_PARTY_NOTICES`; rerun it when Go dependencies change.

Users verify downloads as described in [Getting started](getting-started.md#install-a-prebuilt-mira).
