//! A place of its own for the copies that players read. They aren't meant to stay, so each
//! goes as soon as nobody plays it, and what a crash has left goes with the next start.

use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::{self, Write as _},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};

const PREFIX: &str = "aulora-play-";

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        // Windows keeps a file while something still reads it. Then the next start takes it.
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The copy of one file, in a folder that only this person can open. Everybody who plays it
/// has a clone, and it goes with the last.
#[derive(Clone)]
pub struct LocalCopy {
    folder: Arc<Folder>,
    path: PathBuf,
}

impl LocalCopy {
    /// Begins an empty copy in this folder of the app. It asks the disk, so call it away from the interface's thread.
    ///
    /// # Errors
    ///
    /// If there is no room for one.
    pub fn begin(place: &Path) -> io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        fs::create_dir_all(place)?;
        for _ in 0..1_000 {
            let next = NEXT.fetch_add(1, Relaxed);
            let folder = place.join(format!("{PREFIX}{}-{next}", std::process::id()));
            #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix has modes"))]
            let mut builder = DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            // It has to be new, or it could be somebody else's.
            match builder.create(&folder) {
                Ok(()) => {
                    let path = folder.join("file");
                    let folder = Arc::new(Folder(folder));
                    File::create_new(&path)?;
                    return Ok(Self { folder, path });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error),
            }
        }
        Err(io::ErrorKind::AlreadyExists.into())
    }

    /// Writes the next part at the end.
    ///
    /// # Errors
    ///
    /// If there is no room left.
    pub fn add(&self, bytes: &[u8]) -> io::Result<()> {
        let mut file = OpenOptions::new().append(true).open(&self.path)?;
        file.write_all(bytes)
    }

    /// Gives it the ending that belongs to what is in it, which other programs go by. Nothing
    /// of the name that somebody sent is used.
    ///
    /// # Errors
    ///
    /// If the disk refuses.
    pub fn finish(mut self, ending: &str) -> io::Result<Self> {
        let path = self.folder.0.join(format!("Aulora.{ending}"));
        fs::rename(&self.path, &path)?;
        self.path = path;
        Ok(self)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Takes away what is left of an app that has crashed. Call it once at the start, away from
/// the interface's thread. Copies of an app that still runs stay.
pub fn clear(place: &Path) {
    clear_in(place, std::time::Duration::from_hours(24));
}

fn clear_in(place: &Path, after: std::time::Duration) {
    let Ok(all) = fs::read_dir(place) else { return };
    for one in all.flatten() {
        let name = one.file_name();
        let ours = name.to_str().is_some_and(|name| name.starts_with(PREFIX));
        // Another person's folder can have such a name, and the system doesn't let us in.
        let old = one.metadata().ok().filter(fs::Metadata::is_dir);
        let old = old.and_then(|about| about.modified().ok()?.elapsed().ok());
        if ours && old.is_some_and(|age| age >= after) {
            let _ = fs::remove_dir_all(one.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_copy_goes_with_the_last_who_plays_it() {
        let place = std::env::temp_dir().join(format!("aulora-shelf-{}", std::process::id()));
        fs::create_dir_all(&place).unwrap();
        let copy = LocalCopy::begin(&place).unwrap();
        copy.add(b"RI").unwrap();
        copy.add(b"FF").unwrap();
        let copy = copy.finish("wav").unwrap();
        assert_eq!(fs::read(copy.path()).unwrap(), b"RIFF");
        assert!(copy.path().ends_with("Aulora.wav"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let folder = fs::metadata(copy.path().parent().unwrap()).unwrap();
            assert_eq!(folder.permissions().mode() & 0o777, 0o700);
        }
        let other = copy.clone();
        drop(copy);
        assert!(other.path().exists());
        drop(other);
        assert_eq!(fs::read_dir(&place).unwrap().count(), 0);

        // What a crash leaves, and something that isn't ours.
        let left = LocalCopy::begin(&place).unwrap();
        std::mem::forget(left);
        fs::create_dir(place.join("letters")).unwrap();
        clear_in(&place, Duration::from_hours(1));
        assert_eq!(fs::read_dir(&place).unwrap().count(), 2);
        clear_in(&place, Duration::ZERO);
        let names = fs::read_dir(&place).unwrap().flatten();
        let names: Vec<_> = names.map(|one| one.file_name()).collect();
        assert_eq!(names, ["letters"]);
        fs::remove_dir_all(&place).unwrap();
    }
}
