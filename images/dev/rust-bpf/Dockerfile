# SPDX-License-Identifier: Apache-2.0
# Pinned eBPF build image for swd (plan D24): stable Rust (same tag as RUST_IMAGE in the Makefile) plus a pinned
# nightly with rust-src (build-std for bpfel-unknown-none) and bpf-linker. Used only by `make swd-build`;
# unit tests and clippy run in the plain stable image and never need this one.
FROM rust:1.100.0@sha256:e84068000361bf3d4a5ba2b7647f62893528b1eb9f847d7a23b493f5ce8ea254

ARG NIGHTLY=nightly-2026-11-25
ARG BPF_LINKER=0.13.0
ENV MIRA_BPF_NIGHTLY=${NIGHTLY}

# bpf-linker links the libLLVM that ships inside the nightly toolchain (no system LLVM needed); a symlink keeps the
# run-time library path independent of the CPU architecture.
RUN rustup toolchain install "${NIGHTLY}" --profile minimal --component rust-src \
 && ln -s "$(rustc +"${NIGHTLY}" --print sysroot)/lib" /usr/local/lib/rustc-llvm \
 && RUSTFLAGS="-L native=/usr/local/lib/rustc-llvm -l dylib=LLVM-23-rust-1.102.0-nightly" \
    cargo +"${NIGHTLY}" install bpf-linker --version "${BPF_LINKER}" --locked \
      --no-default-features --features llvm-23,no-llvm-linking --root /usr/local \
 && rm -rf /usr/local/cargo/registry /usr/local/cargo/git

ENV LD_LIBRARY_PATH=/usr/local/lib/rustc-llvm
