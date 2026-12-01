// SPDX-License-Identifier: Apache-2.0
//! mira-swd: the switch data-plane daemon. Stub: loads the embedded XDP object (XDP_PASS only).

use std::process::ExitCode;

use aya::{
    Ebpf,
    programs::{Xdp, XdpMode},
};

/// XDP object embedded at build time (empty unless SWD_EBPF_OBJ was set; see build.rs).
static XDP_OBJ: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/swd-xdp.o"));

fn load() -> Result<Ebpf, String> {
    if XDP_OBJ.is_empty() {
        return Err(
            "no XDP object embedded: build with `make swd-build` (sets SWD_EBPF_OBJ)".into(),
        );
    }
    Ebpf::load(XDP_OBJ).map_err(|e| format!("loading XDP object: {e}"))
}

fn run(args: &[String]) -> Result<(), String> {
    let mut ebpf = load()?;
    let prog: &mut Xdp = ebpf
        .program_mut("swd_xdp")
        .ok_or("program swd_xdp not found in object")?
        .try_into()
        .map_err(|e| format!("swd_xdp is not an XDP program: {e}"))?;
    prog.load().map_err(|e| format!("kernel load: {e}"))?;
    match args {
        [cmd] if cmd == "check" => println!("swd_xdp loaded OK"),
        [cmd, iface] if cmd == "attach" => {
            let name = std::ffi::CString::new(iface.as_str()).map_err(|e| e.to_string())?;
            prog.attach(&name, XdpMode::Default)
                .map_err(|e| format!("attach {iface}: {e}"))?;
            println!("swd_xdp attached to {iface}; Ctrl-C to detach");
            loop {
                std::thread::park();
            }
        }
        _ => return Err("usage: mira-swd check | attach <iface>".into()),
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("mira-swd: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn placeholder_refuses_to_start() {
        // Unit tests build without SWD_EBPF_OBJ; when it is set, the object must be non-empty.
        assert_eq!(
            super::XDP_OBJ.is_empty(),
            std::env::var_os("SWD_EBPF_OBJ").is_none()
        );
    }
}
