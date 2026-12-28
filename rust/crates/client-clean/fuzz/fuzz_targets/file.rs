//! Any bytes are looked at to an end. What comes out has nothing left to clean, and is as
//! long as was said.
#![no_main]

#[path = "../../tests/files/mod.rs"]
mod files;

use libfuzzer_sys::fuzz_target;
use std::sync::LazyLock;

static MADE: LazyLock<Vec<Vec<u8>>> = LazyLock::new(files::all);

fuzz_target!(|data: &[u8]| {
    let Some((first, rest)) = data.split_first() else {
        return;
    };
    // Without a real file to begin with, it would take long to find the first box.
    let Some(made) = MADE.get(usize::from(*first)) else {
        files::checked(rest);
        return;
    };
    let mut file = made.clone();
    for change in rest.chunks_exact(3) {
        let at = usize::from(u16::from_be_bytes([change[0], change[1]]));
        if let Some(byte) = file.get_mut(at) {
            *byte = change[2];
        }
    }
    files::checked(&file);
});
