//! `aulora-bridge-generator <native library> <output directory>`

use std::{env, error::Error, fs, path::PathBuf};

use aulora_bridge_generator::{PACKAGE, java, keep_rules};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let (Some(library), Some(out), None) = (args.next(), args.next(), args.next()) else {
        return Err("usage: aulora-bridge-generator <native library> <output directory>".into());
    };
    let library = library.to_str().ok_or("the library name must be UTF-8")?;
    let out = PathBuf::from(out);
    let package = out.join("java").join(PACKAGE.replace('.', "/"));
    fs::create_dir_all(&package)?;
    for (name, source) in java(library) {
        fs::write(package.join(name), source)?;
    }
    fs::write(out.join("keep.pro"), keep_rules())?;
    Ok(())
}
