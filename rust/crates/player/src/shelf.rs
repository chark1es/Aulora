//! A place of its own for the copies that players read. They aren't meant to stay, so each
//! goes as soon as nobody plays it, and what a crash has left goes with the next start.
//!
//! An app locks a file in each folder for as long as it needs the copy. The system ends that lock
//! with the app, also in a crash. The number of the process says less: another program can have
//! it by then.

use std::{
    fs::{self, DirBuilder, File, OpenOptions, TryLockError},
    io::{self, Write as _},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};

const PREFIX: &str = "aulora-play-";
const LOCK: &str = "in-use";

struct Folder {
    path: PathBuf,
    /// Nothing if this disk can't lock files.
    lock: Option<File>,
}

impl Drop for Folder {
    fn drop(&mut self) {
        if let Some(lock) = self.lock.take() {
            // Closing isn't enough while another program starts, which has every open file for a
            // moment.
            let _ = lock.unlock();
        }
        // Windows keeps a file while something still reads it. Then `clear` takes it.
        let _ = fs::remove_dir_all(&self.path);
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
                    // From here on it goes if anything fails.
                    let mut folder = Folder {
                        path: folder,
                        lock: None,
                    };
                    let lock = File::create_new(folder.path.join(LOCK))?;
                    match lock.try_lock() {
                        Ok(()) => folder.lock = Some(lock),
                        // Another start of the app looks at it right now, and takes it away.
                        Err(TryLockError::WouldBlock) => continue,
                        Err(TryLockError::Error(_)) => {}
                    }
                    let path = folder.path.join("file");
                    File::create_new(&path)?;
                    let folder = Arc::new(folder);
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
        let path = self.folder.path.join(format!("Aulora.{ending}"));
        fs::rename(&self.path, &path)?;
        self.path = path;
        Ok(self)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Takes away every copy that no app needs any more: what a crash has left, and what the system
/// didn't let go when its last player ended. Call it at the start, and some time after somebody
/// has signed out, away from the interface's thread. Copies that somebody plays stay, in this app
/// and in another one.
pub fn clear(place: &Path) {
    clear_in(place, std::time::Duration::from_hours(24));
}

fn clear_in(place: &Path, after: std::time::Duration) {
    let Ok(all) = fs::read_dir(place) else { return };
    for one in all.flatten() {
        let name = one.file_name();
        let ours = name.to_str().is_some_and(|name| name.starts_with(PREFIX));
        // Another person's folder can have such a name, and the system doesn't let us in.
        let Some(about) = one.metadata().ok().filter(fs::Metadata::is_dir) else {
            continue;
        };
        let age = || about.modified().ok()?.elapsed().ok();
        let is_old = || age().is_some_and(|age| age >= after);
        if ours && is_free(&one.path()).unwrap_or_else(is_old) {
            let _ = fs::remove_dir_all(one.path());
        }
    }
}

/// Whether no app needs this folder. Nothing if nobody can tell: an earlier version left no
/// lock, and some disks have none.
fn is_free(folder: &Path) -> Option<bool> {
    let lock = OpenOptions::new()
        .write(true)
        .open(folder.join(LOCK))
        .ok()?;
    match lock.try_lock() {
        Ok(()) => {
            // Windows removes no file that is open.
            let _ = lock.unlock();
            Some(true)
        }
        Err(TryLockError::WouldBlock) => Some(false),
        Err(TryLockError::Error(_)) => None,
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

        fs::remove_dir_all(&place).unwrap();
    }

    fn names(place: &Path) -> Vec<String> {
        let all = fs::read_dir(place).unwrap().flatten();
        let names = all.map(|one| one.file_name().into_string().unwrap());
        let mut names: Vec<_> = names.collect();
        names.sort();
        names
    }

    #[test]
    fn what_a_crash_has_left_goes_and_what_plays_stays() {
        let place = std::env::temp_dir().join(format!("aulora-crash-{}", std::process::id()));
        fs::create_dir_all(place.join("letters")).unwrap();
        // The system has ended this lock with the app.
        let left = place.join(format!("{PREFIX}1-0"));
        fs::create_dir(&left).unwrap();
        fs::write(left.join(LOCK), "").unwrap();
        fs::write(left.join("Aulora.mp4"), "film").unwrap();
        // An earlier version locked nothing.
        let unknown = format!("{PREFIX}1-1");
        fs::create_dir(place.join(&unknown)).unwrap();
        let plays = LocalCopy::begin(&place).unwrap();
        let own = plays.folder.path.file_name().unwrap().to_str().unwrap();
        let own = own.to_owned();
        let sorted = |mut all: Vec<String>| {
            all.sort();
            all
        };
        clear_in(&place, Duration::from_hours(1));
        let stay = vec![unknown, own.clone(), "letters".to_owned()];
        assert_eq!(names(&place), sorted(stay));
        // Nobody can tell, so its age decides.
        clear_in(&place, Duration::ZERO);
        assert_eq!(names(&place), sorted(vec![own, "letters".to_owned()]));
        assert!(plays.path().exists());
        drop(plays);
        assert_eq!(names(&place), ["letters"]);
        fs::remove_dir_all(&place).unwrap();
    }
}
