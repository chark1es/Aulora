use std::{env, fs, path::Path};

use aulora_bridge_generator::{APP, DEVICE};

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let out = env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR");
    for (name, bridge) in [("bridge.rs", &APP), ("device_bridge.rs", &DEVICE)] {
        fs::write(Path::new(&out).join(name), bridge.rust()).expect("write a generated bridge");
    }
}
