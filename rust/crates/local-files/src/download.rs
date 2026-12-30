//! Downloads that are written part by part, and that go on after a restart of the app. Each has an
//! unfinished file of its own beside its target, under a name that nobody takes for the finished
//! one and that nobody else can have. Write down its place before the first part, and use nothing
//! else after a restart: two downloads can go to the same target.
//!
//! **Nothing is touched that isn't surely this download's.** A place says which file was made there,
//! and the sum of a download what has been written into it. At least one of them has to fit.

use std::{
    ffi::OsString,
    fs::{self, File, Metadata, OpenOptions},
    io::{self, ErrorKind, Read as _, Seek as _, SeekFrom, Write as _},
    path::{Path, PathBuf},
};

use aulora_api::attachments::PART;
use sha2::{Digest as _, Sha256};

use crate::{
    names, outside,
    publish::{owner, publish},
};

const ENDING: &str = "aulora-part";
/// Some disks take no more than 255 bytes, with all that is added to it.
const LONGEST: usize = 150;
/// The sum goes over pieces of this size, so that a file is read again without all of it in memory.
const PIECE: usize = 64 * 1024;
const _: () = assert!(PART.is_multiple_of(PIECE as u64));

/// How much of a download is written, and the sum of that. Keep both, and give them back: they are
/// empty in the beginning.
#[derive(Clone, Copy, Debug, Default)]
pub struct Got<'a> {
    pub bytes: u64,
    pub sum: &'a str,
}

/// What came of a part.
#[derive(Debug, PartialEq, Eq)]
pub struct Written {
    /// For the next [`Got`].
    pub sum: String,
    /// The finished file, after the last one.
    pub there: Option<PathBuf>,
}

/// Makes an unfinished file for a download to `target`, and says where it is, in words that are
/// still good after a restart. Nobody else gets the same.
pub fn reserve(target: &Path) -> io::Result<String> {
    let name = target.file_name().ok_or(ErrorKind::InvalidInput)?;
    let name = name.to_string_lossy();
    let name = &name[..name.floor_char_boundary(LONGEST)];
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|_| ErrorKind::Other)?;
    let random = u128::from_be_bytes(random);
    let own = OsString::from(format!("{name}.{random:032x}.{ENDING}"));
    let path = target.with_file_name(own);
    let words = path.to_str().ok_or(ErrorKind::InvalidInput)?;
    let file = File::create_new(&path)?;
    // Without a number, only the bytes say later that it is this one.
    Ok(format!("{}:{words}", owner(&file).unwrap_or_default()))
}

/// Where a file with this name goes in a folder. The name can come from anyone.
pub fn within(folder: &Path, name: &str) -> PathBuf {
    let name = names(name).next().unwrap_or_else(|| "file".into());
    folder.join(name)
}

/// The sum after these bytes.
fn after(sum: &str, bytes: &[u8]) -> String {
    let next = |sum: String, piece: &[u8]| {
        let mut hasher = Sha256::new();
        hasher.update(sum.as_bytes());
        hasher.update(piece);
        let sum = hasher.finalize();
        sum.iter().map(|byte| format!("{byte:02x}")).collect()
    };
    bytes.chunks(PIECE).fold(sum.to_owned(), next)
}

/// Whether the file begins with what this download has written.
fn holds(file: &mut File, got: Got<'_>) -> io::Result<bool> {
    file.seek(SeekFrom::Start(0))?;
    let mut sum = String::new();
    let mut left = got.bytes;
    let mut piece = vec![0; PIECE];
    while left > 0 {
        let length = usize::try_from(left).unwrap_or(PIECE).min(PIECE);
        match file.read_exact(&mut piece[..length]) {
            Err(error) if error.kind() == ErrorKind::UnexpectedEof => return Ok(false),
            read => read?,
        }
        sum = after(&sum, &piece[..length]);
        left -= length as u64;
    }
    Ok(sum == got.sum)
}

/// A second name can be that of the finished file, if the app ended while that got it. Somebody can
/// have changed it since.
#[cfg(unix)]
fn has_one_name(about: &Metadata) -> bool {
    std::os::unix::fs::MetadataExt::nlink(about) == 1
}

/// Nothing gives it a second one there.
#[cfg(not(unix))]
fn has_one_name(_: &Metadata) -> bool {
    true
}

/// The unfinished file at the place that [`reserve`] gave. Nothing if there is none any more, or if
/// it isn't sure that it is the one from there.
fn find(place: &str, got: Got<'_>) -> io::Result<Option<(File, PathBuf)>> {
    let Some((made, path)) = place.split_once(':') else {
        return Ok(None);
    };
    let path = PathBuf::from(path);
    // Whatever a link leads to is another file.
    let is_file = match fs::symlink_metadata(&path) {
        Ok(about) => about.is_file(),
        Err(error) if error.kind() == ErrorKind::NotFound => false,
        Err(error) => return Err(error),
    };
    if !is_file {
        return Ok(None);
    }
    let mut file = OpenOptions::new().read(true).write(true).open(&path)?;
    let about = file.metadata()?;
    // Not every disk numbers its files for good. Then the bytes say it, or that there are none.
    let is_own = has_one_name(&about)
        && (owner(&file).is_some_and(|own| own == made)
            || match got.bytes {
                0 => about.len() == 0,
                _ => holds(&mut file, got)?,
            });
    Ok(is_own.then_some((file, path)))
}

/// The disk can't give a finished file its name without a danger for others. All of it is there.
fn unnamed(error: io::Error, path: &Path) -> io::Error {
    if error.kind() != ErrorKind::Unsupported {
        return error;
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let words = format!(
        "This disk can’t give a finished file its name safely. All of it is there as “{name}”. \
         Rename that before you remove the download here, or save it in another folder."
    );
    io::Error::new(ErrorKind::Unsupported, words)
}

/// What to say to people about an error of [`write`], if it knows more than that it didn't work.
pub fn told(error: &io::Error) -> Option<String> {
    // The system's own have no words of ours.
    let own = error
        .get_ref()
        .filter(|_| error.kind() == ErrorKind::Unsupported);
    own.map(ToString::to_string)
}

/// Writes the part behind `got` into the `place` that [`reserve`] gave. The same part twice does no
/// harm, and a gap is an error, as is a place that isn't this download's any more. With the last one
/// the file gets the name of its `target`, and this says where it is: a file that is there stays,
/// and this one gets a number. If the disk can't do that, the unfinished file stays, with all that is in
/// it, and [`told`] says so.
pub fn write(
    place: &str,
    target: &Path,
    got: Got<'_>,
    bytes: &[u8],
    is_last: bool,
) -> io::Result<Written> {
    let (mut file, path) = find(place, got)?.ok_or(ErrorKind::NotFound)?;
    if got.bytes > file.metadata()?.len() {
        return Err(ErrorKind::InvalidInput.into());
    }
    file.seek(SeekFrom::Start(got.bytes))?;
    file.write_all(bytes)?;
    let sum = after(got.sum, bytes);
    if !is_last {
        return Ok(Written { sum, there: None });
    }
    // Something longer could be left of an earlier try.
    file.set_len(got.bytes + bytes.len() as u64)?;
    file.sync_all()?;
    drop(file);
    outside::mark(&path);
    let name = target.file_name().ok_or(ErrorKind::InvalidInput)?;
    let numbered = names(&name.to_string_lossy()).skip(1);
    let numbered = numbered.map(|name| target.with_file_name(name));
    for own in std::iter::once(target.to_owned()).chain(numbered) {
        if publish(&path, &own).map_err(|error| unnamed(error, &path))? {
            let there = Some(own);
            return Ok(Written { sum, there });
        }
    }
    Err(ErrorKind::AlreadyExists.into())
}

/// After a restart: how much of `got` is there. That is all of it or nothing, because the app may
/// have ended before the disk had all of the bytes, and then others stand in their place. `None` if
/// the file isn't there, or isn't surely this download's: then it needs a new [place](reserve).
pub fn written(place: &str, got: Got<'_>) -> Option<u64> {
    let (mut file, _) = find(place, got).ok()??;
    let is_there = holds(&mut file, got).is_ok_and(|there| there);
    Some(if is_there { got.bytes } else { 0 })
}

/// Nobody wants the rest any more. A finished file stays, and so does one that isn't surely this
/// download's.
pub fn forget(place: &str, got: Got<'_>) -> io::Result<()> {
    let Some((file, path)) = find(place, got)? else {
        return Ok(());
    };
    drop(file);
    match fs::remove_file(path) {
        Err(error) if error.kind() != ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Folder;

    /// Where the place says that the file is.
    fn path(place: &str) -> &Path {
        Path::new(place.split_once(':').unwrap().1)
    }

    fn got(bytes: u64, sum: &str) -> Got<'_> {
        Got { bytes, sum }
    }

    const NONE: Got<'static> = Got { bytes: 0, sum: "" };

    /// All of a file in one part.
    fn whole(place: &str, target: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
        Ok(write(place, target, NONE, bytes, true)?.there.unwrap())
    }

    #[test]
    fn a_download_goes_on_after_a_restart() {
        let folder = Folder::new("download");
        let target = within(&folder.0, "../plan.pdf");
        assert_eq!(target, folder.0.join("plan.pdf"));
        let place = reserve(&target).unwrap();
        assert_eq!(written(&place, NONE), Some(0));
        let (one, two) = (vec![1; PIECE], vec![2; PIECE + 5]);
        let first = write(&place, &target, NONE, &one, false).unwrap();
        assert_eq!(first.there, None);
        // The app ends before it could write down the second part, and loads that again.
        let had = got(PIECE as u64, &first.sum);
        write(&place, &target, had, &two, false).unwrap();
        assert_eq!(written(&place, had), Some(PIECE as u64));
        assert!(!target.exists());
        let gap = got(9 * PIECE as u64, &first.sum);
        assert!(write(&place, &target, gap, b"gap", false).is_err());
        let last = write(&place, &target, had, &two[..5], true).unwrap();
        assert_eq!(last.there.as_ref(), Some(&target));
        assert_eq!(fs::read(&target).unwrap(), [&one[..], &two[..5]].concat());
        assert_eq!(folder.names(), ["plan.pdf"]);
        // It isn't made anew by somebody who comes late.
        assert_eq!(written(&place, had), None);
        assert!(write(&place, &target, NONE, b"tiles", true).is_err());
    }

    /// The disk had the length of the file before its bytes when the computer lost its power.
    #[test]
    fn bytes_that_never_reached_the_disk_are_loaded_again() {
        let folder = Folder::new("power");
        let target = folder.0.join("plan.pdf");
        let place = reserve(&target).unwrap();
        let first = write(&place, &target, NONE, &[1; PIECE], false).unwrap();
        let had = got(PIECE as u64, &first.sum);
        let mut file = OpenOptions::new().write(true).open(path(&place)).unwrap();
        file.seek(SeekFrom::Start(100)).unwrap();
        file.write_all(&[0; 100]).unwrap();
        drop(file);
        assert_eq!(written(&place, had), Some(0));
        whole(&place, &target, b"tiles").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"tiles");
    }

    /// The file is finished, but the app ends before it has written that down. Until the next start
    /// something else has come to the same place.
    #[test]
    fn a_file_that_somebody_else_has_put_there_is_never_touched() {
        let folder = Folder::new("theirs");
        let target = folder.0.join("plan.pdf");
        for (theirs, had) in [(vec![7; PIECE + 9], PIECE), (vec![7; 9], 0)] {
            let place = reserve(&target).unwrap();
            let sum = after("", &vec![1; had]);
            let had = got(had as u64, &sum);
            // Beside it, so that it can't get the number of the one that was there.
            let other = folder.0.join("theirs");
            fs::write(&other, &theirs).unwrap();
            fs::rename(&other, path(&place)).unwrap();
            assert_eq!(written(&place, had), None);
            assert!(write(&place, &target, had, b"tiles", true).is_err());
            forget(&place, had).unwrap();
            assert_eq!(fs::read(path(&place)).unwrap(), theirs);
            assert!(!target.exists());
        }
        // Nor is anything that a link leads to, or a place that nobody has made.
        #[cfg(unix)]
        {
            let place = reserve(&target).unwrap();
            let theirs = folder.0.join("empty");
            fs::write(&theirs, "").unwrap();
            fs::remove_file(path(&place)).unwrap();
            std::os::unix::fs::symlink(&theirs, path(&place)).unwrap();
            assert!(whole(&place, &target, b"tiles").is_err());
            assert_eq!(fs::read(&theirs).unwrap(), b"");
        }
        assert_eq!(written(target.to_str().unwrap(), NONE), None);
    }

    /// Without another way the finished file has two names for a moment.
    #[cfg(unix)]
    #[test]
    fn a_finished_file_with_two_names_is_not_written_into_again() {
        let folder = Folder::new("names");
        let target = folder.0.join("plan.pdf");
        let place = reserve(&target).unwrap();
        fs::write(path(&place), "tiles").unwrap();
        fs::hard_link(path(&place), &target).unwrap();
        fs::write(&target, "changed since").unwrap();
        assert_eq!(written(&place, NONE), None);
        assert!(whole(&place, &target, b"tiles").is_err());
        assert_eq!(fs::read(&target).unwrap(), b"changed since");
    }

    /// As on a stick that numbers its files anew each time that it is put in.
    #[test]
    fn a_file_with_another_number_is_known_by_its_bytes() {
        let folder = Folder::new("number");
        let target = folder.0.join("plan.pdf");
        let place = reserve(&target).unwrap();
        let first = write(&place, &target, NONE, &[1; PIECE], false).unwrap();
        let had = got(PIECE as u64, &first.sum);
        let place = format!("0-0:{}", path(&place).display());
        assert_eq!(written(&place, had), Some(PIECE as u64));
        let last = write(&place, &target, had, b"s", true).unwrap();
        assert_eq!(last.there, Some(target));
    }

    #[test]
    fn two_downloads_to_one_target_never_share_a_file() {
        let folder = Folder::new("same");
        let target = folder.0.join("plan.pdf");
        let places = [reserve(&target).unwrap(), reserve(&target).unwrap()];
        assert_ne!(path(&places[0]), path(&places[1]));
        let ones = write(&places[0], &target, NONE, b"tiles", false).unwrap();
        let others = write(&places[1], &target, NONE, b"slate", false).unwrap();
        // Giving one up leaves the other alone.
        let third = reserve(&target).unwrap();
        forget(&third, NONE).unwrap();
        forget(&third, NONE).unwrap();
        let ends = |place: &str, sum: &str| {
            let done = write(place, &target, got(5, sum), b"", true).unwrap();
            fs::read(done.there.unwrap()).unwrap()
        };
        assert_eq!(ends(&places[0], &ones.sum), b"tiles");
        assert_eq!(ends(&places[1], &others.sum), b"slate");
        assert_eq!(folder.names(), ["plan (2).pdf", "plan.pdf"]);
    }

    #[test]
    fn nothing_that_is_there_is_ever_replaced() {
        let folder = Folder::new("taken");
        let target = folder.0.join("plan.pdf");
        let place = reserve(&target).unwrap();
        fs::write(&target, "theirs").unwrap();
        let there = whole(&place, &target, b"tiles").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"theirs");
        assert_eq!(there, folder.0.join("plan (2).pdf"));
        // Somebody's empty file is theirs too.
        let map = folder.0.join("map.pdf");
        let place = reserve(&map).unwrap();
        fs::write(&map, "").unwrap();
        let there = whole(&place, &map, b"slate").unwrap();
        assert_eq!(there, folder.0.join("map (2).pdf"));
        assert_eq!(fs::read(&map).unwrap(), b"");
        // So is a name that another unfinished download has, however odd it is.
        let part = reserve(&map).unwrap();
        let place = reserve(path(&part)).unwrap();
        let there = whole(&place, path(&part), b"slate").unwrap();
        assert_ne!(there, path(&part));
        write(&part, &map, NONE, b"tiles", false).unwrap();
        assert_eq!(fs::read(there).unwrap(), b"slate");
    }

    #[test]
    fn whoever_has_to_rename_a_file_is_told_which() {
        let path = Path::new("/trip/plan.pdf.1f.aulora-part");
        let error = unnamed(ErrorKind::Unsupported.into(), path);
        assert!(told(&error).unwrap().contains("“plan.pdf.1f.aulora-part”"));
        let other = unnamed(ErrorKind::StorageFull.into(), path);
        assert_eq!(other.kind(), ErrorKind::StorageFull);
        assert_eq!(told(&other), None);
        assert_eq!(told(&ErrorKind::Unsupported.into()), None);
    }

    #[test]
    fn a_long_name_still_fits_with_what_is_added() {
        let folder = Folder::new("long");
        let target = folder.0.join(format!("{}.pdf", "ä".repeat(120)));
        let place = reserve(&target).unwrap();
        assert_eq!(whole(&place, &target, b"tiles").unwrap(), target);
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
                            whole(&place, target, &words(number)).unwrap()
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
