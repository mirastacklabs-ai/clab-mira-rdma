// SPDX-License-Identifier: Apache-2.0
//! Embeds the XDP object built by `make swd-build`. If SWD_EBPF_OBJ is unset, an empty placeholder is embedded so
//! that unit tests and clippy need no eBPF toolchain; the daemon then refuses to start.

use std::{env, fs, path::PathBuf};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("swd-xdp.o");
    println!("cargo:rerun-if-env-changed=SWD_EBPF_OBJ");
    match env::var_os("SWD_EBPF_OBJ") {
        Some(p) => {
            println!("cargo:rerun-if-changed={}", PathBuf::from(&p).display());
            fs::copy(&p, &out).unwrap_or_else(|e| panic!("SWD_EBPF_OBJ={p:?}: {e}"));
        }
        None => fs::write(&out, []).expect("write placeholder"),
    }
}
