use std::{env, fs, path::Path};

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let out = env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR");
    fs::write(
        Path::new(&out).join("bridge.rs"),
        aulora_bridge_generator::rust(),
    )
    .expect("write the generated bridge");
}
