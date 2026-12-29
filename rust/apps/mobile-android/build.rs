use std::{collections::BTreeSet, env, fs, path::Path, process::Command};

use aulora_bridge_generator::{APP, DEVICE};

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let out = env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR");
    let out = Path::new(&out);
    for (name, bridge) in [("app.rs", &APP), ("device.rs", &DEVICE)] {
        fs::write(out.join(name), bridge.rust()).expect("write a generated bridge");
    }
    // Which app the device tests look for. build.sh says it, because what ships has another ID.
    println!("cargo::rerun-if-env-changed=AULORA_TESTED_APP");
    let tested = env::var("AULORA_TESTED_APP");
    let tested = tested.unwrap_or_else(|_| "dev.spwnd.aulora.preview".into());
    println!("cargo::rustc-env=AULORA_TESTED_APP={tested}");
    let has_calls = env::var_os("CARGO_FEATURE_CALLS").is_some();
    if has_calls && env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android") {
        export_webrtc(out);
    }
}

/// libwebrtc's Java classes find its functions by their names. The linker would leave them out,
/// because no Rust calls them, and Rust hides whatever isn't its own.
fn export_webrtc(out: &Path) {
    let needed = |name: &str| {
        println!("cargo::rerun-if-env-changed={name}");
        env::var(name).unwrap_or_else(|_| panic!("build.sh sets {name}"))
    };
    let library = Path::new(&needed("LK_CUSTOM_WEBRTC")).join("lib/libwebrtc.a");
    let listed = Command::new(needed("AULORA_READELF"))
        .args(["--wide", "--symbols"])
        .arg(&library)
        .output()
        .expect("run readelf");
    assert!(listed.status.success(), "readelf can't read {library:?}");
    let listed = String::from_utf8_lossy(&listed.stdout);
    let names = listed
        .lines()
        .filter_map(|line| line.split_whitespace().last());
    let names: BTreeSet<_> = names
        .filter(|name| name.starts_with("Java_livekit_org_"))
        .collect();
    assert!(!names.is_empty(), "{library:?} has nothing for Java");

    let mut script = String::from("AULORA_WEBRTC {\n    global:\n");
    for name in names {
        println!("cargo::rustc-cdylib-link-arg=-Wl,--undefined={name}");
        script += &format!("        {name};\n");
    }
    script += "};\n";
    let file = out.join("webrtc.map");
    fs::write(&file, script).expect("write the linker's list");
    println!(
        "cargo::rustc-cdylib-link-arg=-Wl,--version-script={}",
        file.display()
    );
}
