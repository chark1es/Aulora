//! Downloads that are written part by part, and that go on after a restart of the app. What is
//! there of one lies beside its place, under a name that nobody takes for the finished file.

use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Seek as _, SeekFrom, Write as _},
    path::{Path, PathBuf},
};

use crate::names;

const PART: &str = ".aulora-part";

/// How much of a download is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Written {
    Nothing,
    /// So many bytes of it. The app may have ended before all of them were on the disk, so go
    /// on from the smaller of this and your own record.
    Part(u64),
    /// A file with this size has its name, and nothing is unfinished. It is the download if
    /// you had written the last part, and otherwise somebody else's.
    Whole(u64),
}

fn part_of(target: &Path) -> io::Result<PathBuf> {
    let name = target.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let mut name = OsString::from(name);
    name.push(PART);
    Ok(target.with_file_name(name))
}

/// Finds a place in this folder for a file with this name, which can come from anyone. If the
/// name is taken, it gets a number. Nobody else gets the place, until [`forget`] or the last
/// [`write`].
pub fn place(folder: &Path, name: &str) -> io::Result<PathBuf> {
    for name in names(name) {
        let target = folder.join(name);
        if fs::symlink_metadata(&target).is_ok() {
            continue;
        }
        match File::create_new(part_of(&target)?) {
            Ok(_) => return Ok(target),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Writes a part of the file at `from`. The same part twice does no harm, and a gap is an
/// error. With the last one the file gets its name, and this says where it is: a file that has
/// appeared there meanwhile stays, and this one gets a number.
pub fn write(target: &Path, from: u64, bytes: &[u8], is_last: bool) -> io::Result<Option<PathBuf>> {
    let part = part_of(target)?;
    let mut file = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&part)?;
    if from > file.metadata()?.len() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    file.seek(SeekFrom::Start(from))?;
    file.write_all(bytes)?;
    if !is_last {
        return Ok(None);
    }
    // Something longer could be left of an earlier try.
    file.set_len(from + bytes.len() as u64)?;
    file.sync_all()?;
    drop(file);
    let name = target.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let numbered = names(&name.to_string_lossy()).skip(1);
    let numbered = numbered.map(|name| target.with_file_name(name));
    for own in std::iter::once(target.to_owned()).chain(numbered) {
        // Renaming would replace a file, so the name is taken first.
        match File::create_new(&own) {
            Ok(_) => {}
            // The app can have ended right here. Nothing is lost with an empty one.
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                let there = fs::symlink_metadata(&own)?;
                if !there.is_file() || there.len() > 0 {
                    continue;
                }
            }
            Err(error) => return Err(error),
        }
        fs::rename(&part, &own)?;
        return Ok(Some(own));
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// What is there of a download, such as after a restart.
pub fn written(target: &Path) -> Written {
    let size = |path: &Path| {
        let about = fs::symlink_metadata(path).ok()?;
        about.is_file().then_some(about.len())
    };
    let part = part_of(target).ok().and_then(|part| size(&part));
    match (part, size(target)) {
        (Some(part), _) => Written::Part(part),
        (None, Some(whole)) => Written::Whole(whole),
        (None, None) => Written::Nothing,
    }
}

/// Nobody wants the rest any more. A finished file stays.
pub fn forget(target: &Path) -> io::Result<()> {
    match fs::remove_file(part_of(target)?) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Folder;

    #[test]
    fn a_download_goes_on_after_a_restart() {
        let folder = Folder::new("download");
        let target = place(&folder.0, "../plan.pdf").unwrap();
        assert_eq!(target, folder.0.join("plan.pdf"));
        assert_eq!(written(&target), Written::Part(0));
        assert_eq!(write(&target, 0, b"tile", false).unwrap(), None);
        // Only what the app remembers counts, and it writes the rest again.
        assert_eq!(written(&target), Written::Part(4));
        assert!(!target.exists());
        assert_eq!(write(&target, 2, b"les", false).unwrap(), None);
        assert!(write(&target, 9, b"gap", false).is_err());
        let there = write(&target, 4, b"s", true).unwrap();
        assert_eq!(there.as_deref(), Some(&*target));
        assert_eq!(fs::read(&target).unwrap(), b"tiles");
        assert_eq!(written(&target), Written::Whole(5));
        assert_eq!(folder.names(), ["plan.pdf"]);
    }

    #[test]
    fn nothing_that_is_there_is_ever_replaced() {
        let folder = Folder::new("taken");
        fs::write(folder.0.join("plan.pdf"), "mine").unwrap();
        let one = place(&folder.0, "plan.pdf").unwrap();
        let other = place(&folder.0, "plan.pdf").unwrap();
        assert_eq!(one, folder.0.join("plan (2).pdf"));
        assert_eq!(other, folder.0.join("plan (3).pdf"));
        // Somebody else saves something under this name before it is finished.
        fs::write(&one, "theirs").unwrap();
        let there = write(&one, 0, b"tiles", true).unwrap().unwrap();
        assert_eq!(fs::read(&one).unwrap(), b"theirs");
        assert_eq!(fs::read(&there).unwrap(), b"tiles");
        assert_ne!(there, one);
        // The app ended between taking the name and giving it to the file.
        write(&other, 0, b"slate", false).unwrap();
        fs::write(&other, "").unwrap();
        assert_eq!(write(&other, 0, b"slate", true).unwrap(), Some(other));
        assert_eq!(fs::read(folder.0.join("plan.pdf")).unwrap(), b"mine");
        let last = place(&folder.0, "map.pdf").unwrap();
        forget(&last).unwrap();
        forget(&last).unwrap();
        assert_eq!(written(&last), Written::Nothing);
        assert!(folder.names().iter().all(|name| !name.ends_with(PART)));
    }
}
