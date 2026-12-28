//! A folder for one test.
use std::{fs, path::PathBuf};

pub struct Room(pub PathBuf);

impl Room {
    pub fn new(test: &str) -> Self {
        let name = format!("aulora-update-{test}-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
