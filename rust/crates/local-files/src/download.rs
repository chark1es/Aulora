//! Downloads that are written part by part, and that go on after a restart of the app. Each has an
//! unfinished file of its own beside its target, under a name that nobody takes for the finished
//! one. Write down its place before the first part, and use nothing else after a restart: two
//! downloads can go to the same target.

use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Seek as _, SeekFrom, Write as _},
    path::{Path, PathBuf},
};

use crate::{names, outside, publish::publish};

const PART: &str = "aulora-part";
/// So many downloads can go to one target at the same time.
const MOST: u32 = 10_000;

/// Makes an unfinished file for a download to `target`, and says where it is. Nobody else gets the
/// same, until [`forget`] or the last [`write`].
pub fn reserve(target: &Path) -> io::Result<PathBuf> {
    let name = target.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    for number in 1..MOST {
        let mut own = OsString::from(name);
        own.push(match number {
            1 => format!(".{PART}"),
            _ => format!(".{number}.{PART}"),
        });
        let place = target.with_file_name(own);
        match File::create_new(&place) {
            Ok(_) => return Ok(place),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Where a file with this name goes in a folder. The name can come from anyone.
pub fn within(folder: &Path, name: &str) -> PathBuf {
    let name = names(name).next().unwrap_or_else(|| "file".into());
    folder.join(name)
}

/// Writes a part of the file at `from`, into the `place` that [`reserve`] gave. The same part
/// twice does no harm, and a gap is an error, as is a place that isn't there any more. With the
/// last one the file gets the name of its `target`, and this says where it is: a file that is
/// there stays, and this one gets a number.
pub fn write(
    place: &Path,
    target: &Path,
    from: u64,
    bytes: &[u8],
    is_last: bool,
) -> io::Result<Option<PathBuf>> {
    let mut file = OpenOptions::new().write(true).open(place)?;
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
    outside::mark(place);
    let name = target.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let numbered = names(&name.to_string_lossy()).skip(1);
    let numbered = numbered.map(|name| target.with_file_name(name));
    for own in std::iter::once(target.to_owned()).chain(numbered) {
        if publish(place, &own)? {
            return Ok(Some(own));
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// So many bytes are at this place, such as after a restart. The app may have ended before all of
/// them were on the disk, so go on from the smaller of this and your own record.
pub fn written(place: &Path) -> u64 {
    let about = fs::symlink_metadata(place).ok();
    about
        .filter(|about| about.is_file())
        .map_or(0, |about| about.len())
}

/// Nobody wants the rest any more. A finished file stays.
pub fn forget(place: &Path) -> io::Result<()> {
    match fs::remove_file(place) {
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
        let target = within(&folder.0, "../plan.pdf");
        assert_eq!(target, folder.0.join("plan.pdf"));
        let place = reserve(&target).unwrap();
        assert_eq!(write(&place, &target, 0, b"tile", false).unwrap(), None);
        // Only what the app remembers counts, and it writes the rest again.
        assert_eq!(written(&place), 4);
        assert!(!target.exists());
        assert_eq!(write(&place, &target, 2, b"les", false).unwrap(), None);
        assert!(write(&place, &target, 9, b"gap", false).is_err());
        let there = write(&place, &target, 4, b"s", true).unwrap();
        assert_eq!(there.as_deref(), Some(&*target));
        assert_eq!(fs::read(&target).unwrap(), b"tiles");
        assert_eq!(folder.names(), ["plan.pdf"]);
        // It isn't made anew by somebody who comes late.
        assert_eq!(written(&place), 0);
        assert!(write(&place, &target, 0, b"tiles", true).is_err());
    }

    #[test]
    fn two_downloads_to_one_target_never_share_a_file() {
        let folder = Folder::new("same");
        let target = folder.0.join("plan.pdf");
        let places = [reserve(&target).unwrap(), reserve(&target).unwrap()];
        assert_ne!(places[0], places[1]);
        write(&places[0], &target, 0, b"tiles", false).unwrap();
        write(&places[1], &target, 0, b"slate", false).unwrap();
        // Giving one up leaves the other alone.
        let third = reserve(&target).unwrap();
        forget(&third).unwrap();
        forget(&third).unwrap();
        let one = write(&places[0], &target, 5, b"", true).unwrap().unwrap();
        let other = write(&places[1], &target, 5, b"", true).unwrap().unwrap();
        assert_eq!(fs::read(one).unwrap(), b"tiles");
        assert_eq!(fs::read(other).unwrap(), b"slate");
        assert_eq!(folder.names(), ["plan (2).pdf", "plan.pdf"]);
    }

    #[test]
    fn nothing_that_is_there_is_ever_replaced() {
        let folder = Folder::new("taken");
        let target = folder.0.join("plan.pdf");
        let place = reserve(&target).unwrap();
        fs::write(&target, "theirs").unwrap();
        let there = write(&place, &target, 0, b"tiles", true).unwrap().unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"theirs");
        assert_eq!(there, folder.0.join("plan (2).pdf"));
        // Somebody's empty file is theirs too.
        let map = folder.0.join("map.pdf");
        let place = reserve(&map).unwrap();
        fs::write(&map, "").unwrap();
        let there = write(&place, &map, 0, b"slate", true).unwrap();
        assert_eq!(there, Some(folder.0.join("map (2).pdf")));
        assert_eq!(fs::read(&map).unwrap(), b"");
        // So is a name that another unfinished download has, however odd it is.
        let part = reserve(&map).unwrap();
        let place = reserve(&part).unwrap();
        let there = write(&place, &part, 0, b"slate", true).unwrap().unwrap();
        assert_ne!(there, part);
        assert_eq!(write(&part, &map, 0, b"tiles", false).unwrap(), None);
        assert_eq!(fs::read(there).unwrap(), b"slate");
    }

    #[test]
    fn downloads_that_are_done_at_the_same_moment_all_stay() {
        const MANY: usize = 8;
        let folder = Folder::new("moment");
        let target = folder.0.join("plan.pdf");
        for round in 0..20 {
            let words = |number: usize| format!("{round} {number}").into_bytes();
            let starts = std::sync::Barrier::new(MANY);
            let there: Vec<PathBuf> = std::thread::scope(|scope| {
                let all: Vec<_> = (0..MANY)
                    .map(|number| {
                        let (target, starts) = (&target, &starts);
                        let place = reserve(target).unwrap();
                        scope.spawn(move || {
                            starts.wait();
                            let done = write(&place, target, 0, &words(number), true);
                            done.unwrap().unwrap()
                        })
                    })
                    .collect();
                all.into_iter().map(|one| one.join().unwrap()).collect()
            });
            for (number, path) in there.iter().enumerate() {
                assert_eq!(fs::read(path).unwrap(), words(number), "{}", path.display());
            }
        }
        assert_eq!(folder.names().len(), 20 * MANY, "and nothing else is left");
    }
}
