//! Puts the licences of the system that an app is built for into it, at a seventh of their
//! size.

use std::{env, fs, path::Path};

fn main() {
    let system = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    // Tests can run elsewhere too.
    let system = match system.as_str() {
        "android" | "ios" | "macos" | "windows" => &system,
        _ => "linux",
    };
    let file = format!("data/{system}.json");
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed={file}");
    let data = fs::read(&file).expect("notices.py writes it");
    let small = miniz_oxide::deflate::compress_to_vec(&data, 9);
    let out = env::var_os("OUT_DIR").expect("Cargo sets it");
    fs::write(Path::new(&out).join("notices"), small).expect("it can be written");
}
