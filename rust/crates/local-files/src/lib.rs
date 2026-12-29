//! Files and pictures on this computer, for every section of the desktop app: reading what
//! someone chose, saving what someone wants to keep, and drawing pictures within limits. All
//! of it can take a while, so call it away from the interface's thread.

mod cleaned;
pub mod disk;
pub mod download;
pub mod folder;
mod outside;
pub mod picture;
mod publish;

pub use aulora_client_clean::{REMOVE, SEND, WARNING};
use aulora_client_files::words::clean;

/// Windows takes these for devices, whatever ending they have.
fn is_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    let stem = stem.to_ascii_uppercase();
    let numbered = |kind: &str| {
        let number = stem.strip_prefix(kind);
        number.is_some_and(|number| number.chars().count() == 1 && number != "0")
    };
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered("COM") || numbered("LPT")
}

/// What to call a file whose name can come from anyone, on every system: first by its own
/// name, and then with a number.
fn names(name: &str) -> impl Iterator<Item = String> + use<> {
    let mut name = clean(name);
    if is_device(&name) {
        name.insert(0, '_');
    }
    (1..1_000_u32).map(move |number| {
        if number == 1 {
            return name.clone();
        }
        let (stem, ending) = name.split_at(name.rfind('.').unwrap_or(name.len()));
        format!("{stem} ({number}){ending}")
    })
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf};

    use super::*;

    /// A folder of its own, which goes with the test.
    pub struct Folder(pub PathBuf);

    impl Folder {
        pub fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("aulora-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        pub fn names(&self) -> Vec<String> {
            let all = fs::read_dir(&self.0).unwrap();
            let all = all.map(|one| one.unwrap().file_name().into_string().unwrap());
            let mut all: Vec<String> = all.collect();
            all.sort();
            all
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_name_is_good_on_every_system() {
        for (name, is_one) in [
            ("nul.txt", true),
            ("Com1", true),
            ("COM0", false),
            ("console.log", false),
        ] {
            assert_eq!(is_device(name), is_one, "{name}");
        }
        let first = |name: &str| names(name).take(2).collect::<Vec<_>>();
        assert_eq!(first("a/b.tar"), ["ab.tar", "ab (2).tar"]);
        assert_eq!(first("NUL"), ["_NUL", "_NUL (2)"]);
    }
}
