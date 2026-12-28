//! Copies of the files that someone adds to a message, until the server has them. A phone lets
//! an app read a picked file only for a moment, so it is copied first and read from there, a
//! part at a time.
//!
//! They aren't in the sealed store, because a video doesn't fit there. The phone encrypts them
//! as it does all of the app's files. Each account has a folder, so that signing out takes
//! everything along. The folder has to be private to the app, and left out of backups.
//!
//! All of this waits for the disk. Never call it on the main thread.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Read as _, Seek as _, SeekFrom, Write as _},
    ops::Range,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
};

use aulora_client_clean::{Outcome, Piece, Plan, plan};
use aulora_drive::Finding;

/// More than anyone asks for at once, so that a wrong number can't fill the memory.
const LARGEST_PART: u64 = 8 * 1024 * 1024;
/// While a file is being copied.
const UNFINISHED: &str = "part";
/// While a photo or a film is written again without the place where it was taken.
const CLEANED: &str = "clean";
/// The small picture of a file.
const SMALL: &str = "small";

/// A file that is here to stay until the server has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kept {
    /// Its name here.
    pub source: String,
    pub size: u64,
    /// It may say where it was taken, and that couldn't be taken out.
    pub asks: bool,
}

pub struct Copies {
    root: PathBuf,
    /// Whether the place where a photo was taken goes at once. In Drive someone is asked first.
    cleans: bool,
    /// Those that this run of the app has made. They may not be known to anyone yet.
    fresh: Mutex<BTreeSet<String>>,
    /// How often someone has signed out of each account.
    clears: Mutex<BTreeMap<String, u64>>,
}

/// Names come back from a file on the disk, and never lead out of the folder.
fn is_name(name: &str) -> bool {
    (8..=64).contains(&name.len()) && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn too_large() -> io::Error {
    io::Error::from(io::ErrorKind::FileTooLarge)
}

fn wrong() -> io::Error {
    io::Error::from(io::ErrorKind::InvalidInput)
}

/// Takes the place and the camera out of a photo or a film, and says how large it is then, and
/// whether someone has to be asked because that didn't work.
fn clean(path: &Path) -> io::Result<(u64, bool)> {
    let mut file = File::options().read(true).write(true).open(path)?;
    let size = file.metadata()?.len();
    let plan = match plan(&mut file)? {
        Outcome::Other | Outcome::Clean(_) => return Ok((size, false)),
        Outcome::Uncleanable(..) => return Ok((size, true)),
        Outcome::Cleaned(plan) => plan,
    };
    if plan.size() == size && stays_in_place(&plan) {
        // A long film isn't written twice.
        replace(&mut file, &plan)?;
    } else {
        let cleaned = path.with_extension(CLEANED);
        let written = write(&mut file, &plan, &cleaned).and_then(|()| fs::rename(&cleaned, path));
        if written.is_err() {
            let _ = fs::remove_file(&cleaned);
        }
        written?;
    }
    // Nobody should have to believe that it worked.
    let again = aulora_client_clean::plan(&mut File::open(path)?)?;
    Ok((plan.size(), !matches!(again, Outcome::Clean(_))))
}

/// What a file says about where it was taken. It changes nothing.
pub(crate) fn look(path: &Path) -> Finding {
    match File::open(path).and_then(|mut file| aulora_client_clean::plan(&mut file)) {
        Ok(Outcome::Other | Outcome::Clean(_)) => Finding::Nothing,
        Ok(Outcome::Cleaned(plan)) => Finding::Tells(plan.kind(), plan.tells()),
        Ok(Outcome::Uncleanable(..)) | Err(_) => Finding::Unsure,
    }
}

/// Takes the place and the camera out of a file. If that didn't work for certain, it is false, and
/// the file is what it was.
pub(crate) fn take_out(path: &Path) -> bool {
    let copy = path.with_extension("copy");
    let cleaned = fs::copy(path, &copy).and_then(|_| clean(&copy));
    let is_clean = matches!(cleaned, Ok((_, false))) && fs::rename(&copy, path).is_ok();
    if !is_clean {
        let _ = fs::remove_file(&copy);
    }
    is_clean
}

/// Whether everything that is kept is where it was.
fn stays_in_place(plan: &Plan) -> bool {
    let mut at = 0;
    plan.pieces().iter().all(|piece| {
        let stays = !matches!(piece, Piece::Keep(range) if range.start != at);
        at += piece.size();
        stays
    })
}

fn replace(file: &mut File, plan: &Plan) -> io::Result<()> {
    let mut at = 0;
    for piece in plan.pieces() {
        if !matches!(piece, Piece::Keep(_)) {
            file.seek(SeekFrom::Start(at))?;
            put(file, piece)?;
        }
        at += piece.size();
    }
    Ok(())
}

fn write(from: &mut File, plan: &Plan, path: &Path) -> io::Result<()> {
    let mut to = File::create(path)?;
    for piece in plan.pieces() {
        if let Piece::Keep(range) = piece {
            from.seek(SeekFrom::Start(range.start))?;
            let copied = io::copy(&mut io::Read::by_ref(from).take(piece.size()), &mut to)?;
            if copied != piece.size() {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
        } else {
            put(&mut to, piece)?;
        }
    }
    Ok(())
}

/// Writes what isn't of the original.
fn put(to: &mut File, piece: &Piece) -> io::Result<()> {
    match piece {
        Piece::Keep(_) => Ok(()),
        Piece::New(bytes) => to.write_all(bytes),
        Piece::Zeros(count) => io::copy(&mut io::repeat(0).take(*count), to).map(|_| ()),
    }
}

/// Also fine if it wasn't there.
fn gone(removed: io::Result<()>) -> bool {
    removed.map_or_else(|why| why.kind() == io::ErrorKind::NotFound, |()| true)
}

impl Copies {
    /// `root` is a folder of the app that nobody else uses.
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            cleans: true,
            fresh: Mutex::default(),
            clears: Mutex::default(),
        }
    }

    /// The same for files that stay as they are.
    pub fn originals(root: PathBuf) -> Self {
        Self {
            cleans: false,
            ..Self::new(root)
        }
    }

    /// What a copy says about where it was taken. It changes nothing.
    pub fn look(&self, owner: &str, source: &str) -> Finding {
        let path = self.path(owner, source);
        path.map_or(Finding::Unsure, |path| look(&path))
    }

    /// Takes the place and the camera out of a copy, and says how large it is then. Nothing if
    /// that didn't work for certain.
    pub fn clean(&self, owner: &str, source: &str) -> Option<u64> {
        let (size, asks) = clean(&self.path(owner, source)?).ok()?;
        (!asks).then_some(size)
    }

    fn fresh(&self) -> MutexGuard<'_, BTreeSet<String>> {
        self.fresh.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn folder(&self, owner: &str) -> Option<PathBuf> {
        is_name(owner).then(|| self.root.join(owner))
    }

    fn path(&self, owner: &str, source: &str) -> Option<PathBuf> {
        let folder = self.folder(owner)?;
        is_name(source).then(|| folder.join(source))
    }

    /// Copies what another app hands over, without the place where a photo or a film was taken.
    /// `owner` is the name of the account's store. `random` makes the name, so that no copy ever takes the
    /// place of another. Fails with [`io::ErrorKind::FileTooLarge`] after `most` bytes, because
    /// a stream can be endless.
    pub fn take(
        &self,
        owner: &str,
        from: impl io::Read,
        most: u64,
        random: [u8; 16],
    ) -> io::Result<Kept> {
        self.make(owner, random, |part| {
            // One more, to tell a file that just fits from one that doesn't.
            let mut from = from.take(most.saturating_add(1));
            let size = io::copy(&mut from, &mut File::create(part)?)?;
            if size > most {
                Err(too_large())
            } else {
                Ok(size)
            }
        })
    }

    /// The same for a file with a path. Where the system can, both share their place on the
    /// disk, and even a long video takes no time.
    pub fn take_file(
        &self,
        owner: &str,
        from: &Path,
        most: u64,
        random: [u8; 16],
    ) -> io::Result<Kept> {
        self.make(owner, random, |part| {
            if fs::metadata(from)?.len() > most {
                return Err(too_large());
            }
            fs::copy(from, part)
        })
    }

    fn make(
        &self,
        owner: &str,
        random: [u8; 16],
        copy: impl FnOnce(&Path) -> io::Result<u64>,
    ) -> io::Result<Kept> {
        let source: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        let path = self.path(owner, &source).ok_or_else(wrong)?;
        fs::create_dir_all(path.parent().ok_or_else(wrong)?)?;
        // Before the file is there, so that nobody takes it for an old one.
        self.fresh().insert(source.clone());
        let part = path.with_extension(UNFINISHED);
        let copied = copy(&part).and_then(|_| {
            let cleaned = if self.cleans {
                clean(&part)?
            } else {
                (fs::metadata(&part)?.len(), false)
            };
            fs::rename(&part, &path)?;
            Ok(cleaned)
        });
        if copied.is_err() {
            let _ = fs::remove_file(&part);
            self.fresh().remove(&source);
        }
        let (size, asks) = copied?;
        Ok(Kept { source, size, asks })
    }

    /// Keeps the small picture of a copy.
    pub fn add_small(&self, owner: &str, source: &str, picture: &[u8]) -> io::Result<()> {
        let path = self.path(owner, source).ok_or_else(wrong)?;
        fs::write(path.with_extension(SMALL), picture)
    }

    /// These bytes of a copy or of its small picture. Nothing if they aren't all there.
    pub fn read(
        &self,
        owner: &str,
        source: &str,
        is_small: bool,
        bytes: Range<u64>,
    ) -> Option<Vec<u8>> {
        let length = bytes.end.checked_sub(bytes.start)?;
        if length > LARGEST_PART {
            return None;
        }
        let mut path = self.path(owner, source)?;
        if is_small {
            path.set_extension(SMALL);
        }
        let mut file = File::open(path).ok()?;
        file.seek(SeekFrom::Start(bytes.start)).ok()?;
        let mut data = vec![0; usize::try_from(length).ok()?];
        file.read_exact(&mut data).ok()?;
        Some(data)
    }

    /// Nobody needs this one any more. False if it may still be there.
    pub fn free(&self, owner: &str, source: &str) -> bool {
        let Some(path) = self.path(owner, source) else {
            return false;
        };
        self.fresh().remove(source);
        let small = gone(fs::remove_file(path.with_extension(SMALL)));
        gone(fs::remove_file(path)) && small
    }

    /// After a start: deletes what an earlier run left and nobody needs. What this run has
    /// copied stays, because it can be on its way to whoever knows what is needed.
    pub fn keep_only(&self, owner: &str, needed: &BTreeSet<String>) {
        let Some(folder) = self.folder(owner) else {
            return;
        };
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let path = entry.path();
            let name = path.file_stem().and_then(|name| name.to_str());
            // Asked each time: a copy can begin meanwhile.
            let stays =
                name.is_some_and(|name| needed.contains(name) || self.fresh().contains(name));
            if !stays {
                let _ = fs::remove_file(path);
            }
        }
    }

    /// How often someone has signed out of this account. A copy that began before the last time
    /// belongs to nobody any more, and has to go.
    pub fn clears(&self, owner: &str) -> u64 {
        let clears = self.clears.lock().unwrap_or_else(PoisonError::into_inner);
        clears.get(owner).copied().unwrap_or_default()
    }

    /// Someone signed out. False if something may still be there.
    pub fn clear(&self, owner: &str) -> bool {
        // Before anything is deleted: a copy that is done later than this sees it.
        let mut clears = self.clears.lock().unwrap_or_else(PoisonError::into_inner);
        *clears.entry(owner.to_owned()).or_default() += 1;
        drop(clears);
        let folder = self.folder(owner);
        folder.is_some_and(|folder| gone(fs::remove_dir_all(folder)))
    }

    /// After a start: deletes everything of accounts that have no store any more, such as when
    /// the app ended while someone signed out. An account whose session the server has ended
    /// still has one, and goes on with its files after the next sign-in.
    pub fn keep_owners(&self, has_store: impl Fn(&str) -> bool) {
        for entry in fs::read_dir(&self.root).into_iter().flatten().flatten() {
            let name = entry.file_name();
            if !name.to_str().is_some_and(&has_store) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIRA: &str = "0123456789abcdef";
    const THEO: &str = "fedcba9876543210";
    const MOST: u64 = 100;

    /// The app's own folder, and one that belongs to another app.
    struct Phone(PathBuf);

    impl Phone {
        fn new(name: &str) -> Self {
            let name = format!("aulora-copies-{name}-{}", std::process::id());
            let phone = Self(std::env::temp_dir().join(name));
            fs::create_dir_all(phone.0.join("other")).unwrap();
            phone
        }

        fn copies(&self) -> Copies {
            Copies::new(self.0.join("app"))
        }

        fn picked(&self, content: &[u8]) -> PathBuf {
            let path = self.0.join("other").join("film.mov");
            fs::write(&path, content).unwrap();
            path
        }

        fn count(&self, owner: &str) -> usize {
            fs::read_dir(self.0.join("app").join(owner)).map_or(0, Iterator::count)
        }
    }

    impl Drop for Phone {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_copy_is_read_in_parts_after_the_original_is_gone() {
        let (phone, content) = (Phone::new("parts"), b"a film in three parts");
        let (copies, picked) = (phone.copies(), phone.picked(content));
        let Kept { source, size, .. } = copies.take_file(MIRA, &picked, MOST, [7; 16]).unwrap();
        assert_eq!(size, content.len() as u64);
        fs::remove_file(picked).unwrap();
        // Another run of the app finds it by its name.
        let copies = phone.copies();
        let mut read = vec![];
        for from in (0..size).step_by(8) {
            let to = (from + 8).min(size);
            read.extend(copies.read(MIRA, &source, false, from..to).unwrap());
        }
        assert_eq!(read, content);
        // Never less than was asked for, and never without end.
        assert_eq!(copies.read(MIRA, &source, false, 8..size + 1), None);
        assert_eq!(copies.read(MIRA, &source, false, 0..u64::MAX), None);
        let backwards = Range { start: 8, end: 0 };
        assert_eq!(copies.read(MIRA, &source, false, backwards), None);
        assert_eq!(copies.read(THEO, &source, false, 0..8), None);
    }

    const PLACE: &[u8] = b"52.5163 north, 13.3777 east";

    fn joined(parts: &[&[u8]]) -> Vec<u8> {
        parts.concat()
    }

    fn png(notes: &[&[u8]]) -> Vec<u8> {
        // Nobody looks at the checksums of what stays as it is.
        let chunk = |name: &[u8], body: &[u8]| {
            joined(&[&(body.len() as u32).to_be_bytes(), name, body, &[0; 4]])
        };
        let notes: Vec<u8> = notes.iter().flat_map(|one| chunk(b"tEXt", one)).collect();
        joined(&[
            b"\x89PNG\r\n\x1a\n",
            &chunk(b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]),
            &notes,
            &chunk(b"IDAT", b"pixels"),
            &chunk(b"IEND", b""),
        ])
    }

    fn film(notes: &[u8]) -> Vec<u8> {
        let part = |name: &[u8], body: &[u8]| {
            joined(&[&(body.len() as u32 + 8).to_be_bytes(), name, body])
        };
        let movie = joined(&[&part(b"mvhd", &[0; 100]), &part(b"udta", notes)]);
        joined(&[
            &part(b"ftyp", b"isom\0\0\0\0isom"),
            &part(b"moov", &movie),
            &part(b"mdat", b"every picture"),
        ])
    }

    /// Whether anything in this folder still says the place, whatever its name is.
    fn says_the_place(phone: &Phone) -> bool {
        let folder = phone.0.join("app").join(MIRA);
        let files = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap());
        let mut contents = files.map(|entry| fs::read(entry.path()).unwrap());
        contents.any(|content| content.windows(PLACE.len()).any(|part| part == PLACE))
    }

    #[test]
    fn a_copy_doesnt_say_where_it_was_made() {
        let phone = Phone::new("place");
        let copies = phone.copies();
        let note = joined(&[&9_u16.to_be_bytes(), b"\xa9xyz", PLACE]);
        // A picture gets shorter. In a film, everything stays where it was.
        let (photo, movie) = (png(&[PLACE]), film(&note));
        for (at, content, size) in [(1, &photo, png(&[]).len()), (2, &movie, movie.len())] {
            let picked = phone.picked(content);
            let kept = copies.take_file(MIRA, &picked, u64::MAX, [at; 16]).unwrap();
            assert_eq!((kept.size, kept.asks), (size as u64, false));
            let there = copies.read(MIRA, &kept.source, false, 0..kept.size);
            assert!(
                there
                    .unwrap()
                    .windows(6)
                    .any(|part| part == b"pixels" || part == b"pictur")
            );
            // The original is somebody else's, and stays as it is.
            assert_eq!(&fs::read(picked).unwrap(), content);
        }
        assert!(!says_the_place(&phone));
        assert_eq!(phone.count(MIRA), 2);
        // The same from another app.
        let kept = copies.take(MIRA, &photo[..], u64::MAX, [3; 16]).unwrap();
        assert!(!kept.asks && !says_the_place(&phone));
    }

    #[test]
    fn someone_is_asked_about_what_can_not_be_cleaned() {
        let phone = Phone::new("asks");
        let photo = png(&[PLACE]);
        let cut = phone.picked(&photo[..photo.len() - 20]);
        let kept = phone.copies().take_file(MIRA, &cut, u64::MAX, [1; 16]);
        assert!(kept.unwrap().asks);
        // Nobody has to answer for a text.
        let text = phone.picked(b"a letter");
        let kept = phone.copies().take_file(MIRA, &text, u64::MAX, [2; 16]);
        assert!(!kept.unwrap().asks);
    }

    #[test]
    fn a_small_picture_goes_with_its_file() {
        let phone = Phone::new("small");
        let copies = phone.copies();
        let source = copies
            .take_file(MIRA, &phone.picked(b"large"), MOST, [1; 16])
            .unwrap()
            .source;
        copies.add_small(MIRA, &source, b"small").unwrap();
        assert_eq!(copies.read(MIRA, &source, true, 0..5).unwrap(), b"small");
        assert_eq!(copies.read(MIRA, &source, false, 0..5).unwrap(), b"large");
        assert!(copies.free(MIRA, &source));
        assert_eq!(phone.count(MIRA), 0);
        // Twice is fine.
        assert!(copies.free(MIRA, &source));
    }

    #[test]
    fn a_start_deletes_what_nobody_needs_and_nothing_that_is_new() {
        let phone = Phone::new("start");
        let earlier = phone.copies();
        let picked = phone.picked(b"film");
        let [kept, left] = [1, 2].map(|n| {
            earlier
                .take_file(MIRA, &picked, MOST, [n; 16])
                .unwrap()
                .source
        });
        earlier.add_small(MIRA, &left, b"small").unwrap();
        // The app ended in the middle of this one.
        let half = format!("{}.{UNFINISHED}", "ab".repeat(16));
        fs::write(phone.0.join("app").join(MIRA).join(half), b"fi").unwrap();

        let copies = phone.copies();
        let new = copies
            .take_file(MIRA, &picked, MOST, [3; 16])
            .unwrap()
            .source;
        copies.keep_only(MIRA, &BTreeSet::from([kept.clone()]));
        assert_eq!(phone.count(MIRA), 2);
        for source in [&kept, &new] {
            assert!(copies.read(MIRA, source, false, 0..4).is_some());
        }
    }

    #[test]
    fn signing_out_takes_everything_of_one_account_along() {
        let phone = Phone::new("out");
        let copies = phone.copies();
        let picked = phone.picked(b"film");
        for owner in [MIRA, THEO] {
            copies.take_file(owner, &picked, MOST, [1; 16]).unwrap();
        }
        assert!(copies.clear(MIRA));
        assert_eq!((phone.count(MIRA), phone.count(THEO)), (0, 1));
        copies.take_file(MIRA, &picked, MOST, [2; 16]).unwrap();
        // The app ended while Theo signed out. Mira isn't signed in either, but has a store.
        phone.copies().keep_owners(|owner| owner == MIRA);
        assert_eq!((phone.count(MIRA), phone.count(THEO)), (1, 0));
    }

    #[test]
    fn a_name_never_leads_out_of_the_folder() {
        let phone = Phone::new("names");
        let copies = phone.copies();
        let picked = phone.picked(b"film");
        for name in ["../other", "..", "", "/etc", "ABCDEF0123456789", "film.mov"] {
            assert!(
                copies.take_file(name, &picked, MOST, [1; 16]).is_err(),
                "{name}"
            );
            assert_eq!(copies.read(MIRA, name, false, 0..1), None, "{name}");
            assert!(!copies.free(MIRA, name) && !copies.clear(name), "{name}");
        }
        assert!(picked.exists());
    }

    #[test]
    fn a_file_that_can_not_be_copied_leaves_nothing() {
        let phone = Phone::new("missing");
        let copies = phone.copies();
        let missing = phone.0.join("other").join("missing");
        assert!(copies.take_file(MIRA, &missing, MOST, [1; 16]).is_err());
        assert_eq!(phone.count(MIRA), 0);
    }

    #[test]
    fn a_stream_is_copied_up_to_the_largest_size() {
        let phone = Phone::new("stream");
        let copies = phone.copies();
        let Kept { source, size, .. } = copies.take(MIRA, &b"film"[..], 4, [1; 16]).unwrap();
        assert_eq!(size, 4);
        assert_eq!(copies.read(MIRA, &source, false, 0..4).unwrap(), b"film");
        // An endless one, and a file that is one byte too large.
        let endless = copies.take(MIRA, io::repeat(0), MOST, [2; 16]);
        let large = copies.take_file(MIRA, &phone.picked(b"films"), 4, [3; 16]);
        for refused in [endless, large] {
            assert_eq!(refused.unwrap_err().kind(), io::ErrorKind::FileTooLarge);
        }
        assert_eq!(phone.count(MIRA), 1);
    }
}
