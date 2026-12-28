//! One small file with where someone was, for the next run of the app. It names things by
//! their IDs. Never put text that somebody wrote into it, or anything secret: drafts belong
//! into the account's sealed store, and sign-ins into the keychain.

use std::{
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
};

use serde::{Serialize, de::DeserializeOwned};

/// Far more than it ever needs. A larger file is damaged.
const LARGEST: u64 = 256 * 1024;

pub struct File(PathBuf);

impl File {
    pub fn new(path: PathBuf) -> Self {
        Self(path)
    }

    /// Nothing if there is none, or none that this version can read. Losing it means only
    /// that the app starts from the beginning.
    pub fn read<T: DeserializeOwned>(&self) -> Option<T> {
        let size = fs::metadata(&self.0).ok()?.len();
        if size > LARGEST {
            return None;
        }
        serde_json::from_slice(&fs::read(&self.0).ok()?).ok()
    }

    /// Leaves the whole old file or the whole new one, even if the phone goes off.
    pub fn write<T: Serialize>(&self, value: &T) -> io::Result<()> {
        let data = serde_json::to_vec(value)?;
        if let Some(folder) = self.0.parent() {
            fs::create_dir_all(folder)?;
        }
        let part = self.part();
        let mut out = fs::File::create(&part)?;
        out.write_all(&data)?;
        out.sync_all()?;
        fs::rename(&part, &self.0)
    }

    fn part(&self) -> PathBuf {
        let mut name = self.0.file_name().unwrap_or_default().to_owned();
        name.push(".part");
        self.0.with_file_name(name)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("aulora-saved-{name}-{}", std::process::id());
            Self(std::env::temp_dir().join(name))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn it_is_replaced_whole() {
        let folder = Folder::new("whole");
        let file = File::new(folder.0.join("app").join("open"));
        assert_eq!(file.read::<Vec<u32>>(), None);
        for value in [vec![1, 2, 3], vec![4]] {
            file.write(&value).unwrap();
            assert_eq!(file.read(), Some(value));
        }
        // Nothing half written stays beside it.
        assert_eq!(fs::read_dir(folder.0.join("app")).unwrap().count(), 1);
    }

    #[test]
    fn a_file_that_makes_no_sense_is_like_none() {
        let folder = Folder::new("sense");
        let file = File::new(folder.0.join("open"));
        file.write(&"text").unwrap();
        assert_eq!(file.read::<Vec<u32>>(), None);
        fs::write(file.path(), b"[1, 2").unwrap();
        assert_eq!(file.read::<Vec<u32>>(), None);
        let endless = format!("[{}1]", "1,".repeat(LARGEST as usize));
        fs::write(file.path(), endless).unwrap();
        assert_eq!(file.read::<Vec<u32>>(), None);
        // The next one replaces it.
        file.write(&vec![7]).unwrap();
        assert_eq!(file.read(), Some(vec![7]));
    }
}
