//! Tells the engine whether the libwebrtc that it links can decode H.264.
//!
//! An archive built without it can't, on Windows and Linux, and then nobody may
//! send it. The archive says so itself, so that nobody has to remember a switch.

use std::{env, fs, path::Path};

fn main() {
    println!("cargo:rustc-check-cfg=cfg(webrtc_without_h264)");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=LK_CUSTOM_WEBRTC");
    let Some(directory) = env::var_os("LK_CUSTOM_WEBRTC") else {
        return;
    };
    let arguments = Path::new(&directory).join("args.gn");
    println!("cargo:rerun-if-changed={}", arguments.display());
    let without = fs::read_to_string(arguments).is_ok_and(|text| {
        text.lines()
            .filter_map(|line| line.split_once('='))
            .any(|(name, value)| name.trim() == "rtc_use_h264" && value.trim() == "false")
    });
    if without {
        println!("cargo:rustc-cfg=webrtc_without_h264");
    }
}
