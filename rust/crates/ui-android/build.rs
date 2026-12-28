use std::{env, fs, path::Path};

use aulora_bridge_generator::UI;

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let out = env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR");
    fs::write(Path::new(&out).join("bridge.rs"), UI.rust()).expect("write the generated bridge");
}
