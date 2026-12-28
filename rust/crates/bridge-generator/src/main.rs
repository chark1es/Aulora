//! `aulora-bridge-generator <native library> <output directory>`

use std::{env, error::Error, fs, path::PathBuf};

use aulora_bridge_generator::Apk;

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let (Some(library), Some(out), None) = (args.next(), args.next(), args.next()) else {
        return Err("usage: aulora-bridge-generator <native library> <output directory>".into());
    };
    let library = library.to_str().ok_or("the library name must be UTF-8")?;
    let apk = Apk::for_library(library).ok_or("no APK has that library")?;
    let out = PathBuf::from(out);
    for source in apk.files() {
        let file = out.join(source.path);
        fs::create_dir_all(file.parent().ok_or("a file needs a directory")?)?;
        fs::write(file, source.text)?;
    }
    Ok(())
}
