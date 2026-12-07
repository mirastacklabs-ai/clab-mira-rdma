# SPDX-License-Identifier: Apache-2.0
# Docs build image: the pinned mkdocs-material image (the digest below) plus mike for
# versioned publishing to gh-pages (plan D79). Used by `make docs-build` and .github/workflows/docs.yml.
FROM squidfunk/mkdocs-material:9.7.7@sha256:51b87149d227691486b5f08993d28c65ca7e4990010664b697265b8e6fcd5287

RUN pip install --no-cache-dir mike==2.1.4

# mike 2.1.4 (2.2.x looks for properdocs.yml). Entrypoint stays `mkdocs`; run mike with `--entrypoint mike`.
