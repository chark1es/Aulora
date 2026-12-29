//! A copy whose parts are still on their way. A player reads it as if all of it were here, and
//! waits in a thread of its own for a part that isn't. That part then comes before the others.

use std::{
    fmt,
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write as _},
    path::Path,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
};

use crate::{Kind, LocalCopy, Refused, look_at};

#[derive(Default)]
struct Parts {
    here: Vec<bool>,
    /// What [`Coming::look_at`] lacks.
    asked: Option<usize>,
    /// Those that a player waits for, the newest last.
    wanted: Vec<usize>,
    /// The one after this comes next if nobody waits.
    last: Option<usize>,
    /// The rest never comes.
    cut: bool,
}

struct Inner {
    /// Nothing if the file has no name any more.
    copy: Option<LocalCopy>,
    file: Mutex<File>,
    size: u64,
    part: u64,
    parts: Mutex<Parts>,
    news: Condvar,
}

/// The copy of a file that is still loading. Everybody who needs it has a clone.
#[derive(Clone)]
pub struct Coming(Arc<Inner>);

/// Whether it is the same copy, and not only a copy of the same file.
impl PartialEq for Coming {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Coming {}

impl fmt::Debug for Coming {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Coming").finish_non_exhaustive()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn open(copy: &LocalCopy) -> io::Result<File> {
    OpenOptions::new().read(true).write(true).open(copy.path())
}

fn bad(what: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

impl Coming {
    /// Takes an empty copy for a file of this size, which comes in parts of `part` bytes.
    ///
    /// # Errors
    ///
    /// If the copy can't be opened.
    pub fn new(copy: LocalCopy, size: u64, part: u64) -> io::Result<Self> {
        let file = open(&copy)?;
        Self::of(file, Some(copy), size, part)
    }

    /// The same without a name on the disk, in this folder of the app. Nobody can open it, not
    /// even another part of the app, and the system takes it back with the last clone, or with
    /// the app if that crashes. It can't be [`Self::finish`]ed.
    ///
    /// On Windows a file keeps its name as long as it is open, so there it only goes with
    /// [`clear`](crate::clear).
    ///
    /// # Errors
    ///
    /// If there is no room for it.
    pub fn nameless(place: &Path, size: u64, part: u64) -> io::Result<Self> {
        let copy = LocalCopy::begin(place)?;
        let file = open(&copy)?;
        // Its name goes with that. What is open stays.
        drop(copy);
        Self::of(file, None, size, part)
    }

    fn of(file: File, copy: Option<LocalCopy>, size: u64, part: u64) -> io::Result<Self> {
        let part = part.max(1);
        let count = usize::try_from(size.div_ceil(part)).map_err(|_| bad("too large"))?;
        let parts = Parts {
            here: vec![false; count],
            ..Parts::default()
        };
        Ok(Self(Arc::new(Inner {
            copy,
            file: Mutex::new(file),
            size,
            part,
            parts: Mutex::new(parts),
            news: Condvar::new(),
        })))
    }

    /// Writes the part that begins at `from`. It asks the disk, so call it away from the
    /// interface's thread.
    ///
    /// # Errors
    ///
    /// If there is no room left, or if that is no part of the file.
    pub fn put(&self, from: u64, bytes: &[u8]) -> io::Result<()> {
        let Inner { size, part, .. } = *self.0;
        let length = part.min(size.saturating_sub(from));
        if !from.is_multiple_of(part) || bytes.len() as u64 != length {
            return Err(bad("not a part"));
        }
        if bytes.is_empty() {
            return Ok(());
        }
        {
            let mut file = lock(&self.0.file);
            file.seek(SeekFrom::Start(from))?;
            file.write_all(bytes)?;
        }
        let index = usize::try_from(from / part).map_err(|_| bad("too large"))?;
        let mut parts = lock(&self.0.parts);
        parts.here[index] = true;
        parts.last = Some(index);
        drop(parts);
        self.0.news.notify_all();
        Ok(())
    }

    /// Where the part begins that should come next. Nothing if all of them are here.
    pub fn next(&self) -> Option<u64> {
        let parts = lock(&self.0.parts);
        let lacks = |index: &usize| !parts.here[*index];
        let wanted = parts.asked.iter().chain(parts.wanted.iter().rev());
        let wanted = wanted.copied().find(lacks);
        let count = parts.here.len();
        let first = parts.last.map_or(0, |last| last + 1);
        let after = || (0..count).map(|step| (first + step) % count).find(lacks);
        let next = wanted.or_else(after)?;
        Some(next as u64 * self.0.part)
    }

    /// How many bytes are here.
    pub fn done(&self) -> u64 {
        let parts = lock(&self.0.parts);
        let here = parts.here.iter().enumerate().filter(|(_, here)| **here);
        let Inner { size, part, .. } = *self.0;
        here.map(|(index, _)| part.min(size - index as u64 * part))
            .sum()
    }

    pub fn is_whole(&self) -> bool {
        lock(&self.0.parts).here.iter().all(|here| *here)
    }

    /// What is in it, as [`look_at`] says of a whole file. Nothing while the parts aren't
    /// here that say so, or that the system's player needs to begin. Those come next.
    ///
    /// # Errors
    ///
    /// Why no player gets this file.
    pub fn look_at(&self) -> Result<Option<Kind>, Refused> {
        self.look_for(cfg!(target_vendor = "apple"))
    }

    /// AVFoundation reads the end of some sounds before it plays them, and gives up if that takes
    /// ten seconds. Later it waits for a part as long as it takes.
    fn look_for(&self, avfoundation: bool) -> Result<Option<Kind>, Refused> {
        let mut glance = Glance {
            coming: self,
            at: 0,
            lacks: None,
        };
        let found = look_at(&mut glance);
        let mut lacks = glance.lacks;
        let mut parts = lock(&self.0.parts);
        let needs_end = |kind: &Kind| matches!(kind.ending, "wav" | "aiff" | "caf");
        if avfoundation && lacks.is_none() && found.as_ref().is_ok_and(needs_end) {
            let last = parts.here.len() - 1;
            lacks = (!parts.here[last]).then_some(last);
        }
        parts.asked = lacks;
        drop(parts);
        if lacks.is_some() {
            return Ok(None);
        }
        found.map(Some)
    }

    /// The finished copy, with the ending that belongs to what is in it. Players that read this
    /// one can go on.
    ///
    /// # Errors
    ///
    /// If something is missing, or the disk refuses.
    pub fn finish(&self, ending: &str) -> io::Result<LocalCopy> {
        if !self.is_whole() {
            return Err(bad("not whole"));
        }
        let copy = self.0.copy.clone().ok_or_else(|| bad("nameless"))?;
        copy.finish(ending)
    }

    /// The rest never comes, so nobody waits for it any more.
    pub fn cut(&self) {
        lock(&self.0.parts).cut = true;
        self.0.news.notify_all();
    }

    /// Where it is, for as long as it has a name.
    #[cfg(any(test, feature = "fixtures"))]
    pub fn path(&self) -> Option<&Path> {
        self.0.copy.as_ref().map(LocalCopy::path)
    }

    /// For one player. It stops to wait when the second one goes.
    pub fn open(&self) -> (Reader, Leash) {
        let coming = self.clone();
        let reader = Reader {
            coming,
            reach: Arc::default(),
        };
        (reader.clone(), Leash(reader))
    }

    fn read(&self, at: u64, into: &mut [u8]) -> io::Result<()> {
        let mut file = lock(&self.0.file);
        file.seek(SeekFrom::Start(at))?;
        file.read_exact(into)
    }

    /// Which part has the byte at `at`, and how many bytes follow in it, itself included.
    fn part_at(&self, at: u64) -> (usize, u64) {
        let Inner { size, part, .. } = *self.0;
        let index = at / part;
        let end = ((index + 1) * part).min(size);
        // `new` has made sure that it fits.
        (usize::try_from(index).unwrap_or(usize::MAX), end - at)
    }
}

/// Reads without waiting, and remembers what it lacked.
struct Glance<'a> {
    coming: &'a Coming,
    at: u64,
    lacks: Option<usize>,
}

impl Read for Glance<'_> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if self.at >= self.coming.0.size || into.is_empty() {
            return Ok(0);
        }
        let (index, rest) = self.coming.part_at(self.at);
        if !lock(&self.coming.0.parts).here[index] {
            self.lacks = Some(index);
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let count = into.len().min(usize::try_from(rest).unwrap_or(usize::MAX));
        self.coming.read(self.at, &mut into[..count])?;
        self.at += count as u64;
        Ok(count)
    }
}

impl Seek for Glance<'_> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::End(by) => self.coming.0.size.checked_add_signed(by),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
        };
        self.at = at.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

#[derive(Default)]
struct Reach {
    left: AtomicBool,
    /// Counts how often somebody went to another place.
    turns: AtomicU64,
}

/// What a player reads with. It waits, so it is never for the interface's thread.
#[derive(Clone)]
pub struct Reader {
    coming: Coming,
    reach: Arc<Reach>,
}

impl Reader {
    pub fn size(&self) -> u64 {
        self.coming.0.size
    }

    /// Fills all of `into` with what stands at `at`. It says how much that is, which is only
    /// less at the end of the file.
    ///
    /// # Errors
    ///
    /// If the player has gone or the rest never comes. It is `Interrupted` if somebody wants
    /// another place, see [`Self::turn`].
    pub fn fill(&self, at: u64, into: &mut [u8]) -> io::Result<usize> {
        let turn = self.reach.turns.load(Relaxed);
        let rest = self.size().saturating_sub(at);
        let all = into.len().min(usize::try_from(rest).unwrap_or(usize::MAX));
        let mut done = 0;
        while done < all {
            let from = at + done as u64;
            let (index, rest) = self.coming.part_at(from);
            self.wait(index, turn)?;
            let count = (all - done).min(usize::try_from(rest).unwrap_or(usize::MAX));
            self.coming.read(from, &mut into[done..done + count])?;
            done += count;
        }
        Ok(done)
    }

    /// Whether there is nothing more to wait for since `turn`.
    fn ends(&self, parts: &Parts, turn: u64) -> bool {
        parts.cut || self.reach.left.load(Relaxed) || self.reach.turns.load(Relaxed) != turn
    }

    fn wait(&self, index: usize, turn: u64) -> io::Result<()> {
        if self.wait_any(&[index], turn)? {
            Ok(())
        } else {
            Err(io::ErrorKind::Interrupted.into())
        }
    }

    /// Waits until one of these parts is here. False if somebody wants another place before that.
    fn wait_any(&self, all: &[usize], turn: u64) -> io::Result<bool> {
        let is_here = |parts: &Parts| all.iter().any(|index| parts.here[*index]);
        let mut parts = lock(&self.coming.0.parts);
        if !is_here(&parts) && !self.ends(&parts, turn) {
            parts.wanted.extend(all);
            let waits = |parts: &mut Parts| !is_here(parts) && !self.ends(parts, turn);
            let news = &self.coming.0.news;
            parts = news
                .wait_while(parts, waits)
                .unwrap_or_else(PoisonError::into_inner);
            for index in all {
                if let Some(own) = parts.wanted.iter().rposition(|wanted| wanted == index) {
                    parts.wanted.remove(own);
                }
            }
        }
        let is_here = is_here(&parts);
        if self.reach.left.load(Relaxed) || (parts.cut && !is_here) {
            Err(io::ErrorKind::ConnectionAborted.into())
        } else {
            Ok(is_here)
        }
    }

    /// What is here of the bytes from `at` on, without waiting. It can be less than there is room
    /// for, and is nothing while their part isn't here, or at the end of the file.
    pub(crate) fn here(&self, at: u64, into: &mut [u8]) -> io::Result<usize> {
        if self.reach.left.load(Relaxed) {
            return Err(io::ErrorKind::ConnectionAborted.into());
        }
        if at >= self.size() || into.is_empty() {
            return Ok(0);
        }
        let (index, rest) = self.coming.part_at(at);
        if !lock(&self.coming.0.parts).here[index] {
            return Ok(0);
        }
        let count = into.len().min(usize::try_from(rest).unwrap_or(usize::MAX));
        self.coming.read(at, &mut into[..count])?;
        Ok(count)
    }

    /// Waits until the byte at one of these places is here, or for the next [`Self::turn`] after
    /// the one that `turn` counted. The part of the last one comes first.
    pub(crate) fn wait_for(&self, places: &[u64], turn: u64) -> io::Result<()> {
        let all: Vec<usize> = places
            .iter()
            .map(|place| self.coming.part_at(*place).0)
            .collect();
        self.wait_any(&all, turn).map(drop)
    }

    pub(crate) fn turns(&self) -> u64 {
        self.reach.turns.load(Relaxed)
    }

    /// Somebody wants another place, so whoever waits right now needn't any more.
    pub fn turn(&self) {
        self.reach.turns.fetch_add(1, Relaxed);
        self.wake();
    }

    fn wake(&self) {
        // Whoever has looked before the change waits by the time that this is free.
        drop(lock(&self.coming.0.parts));
        self.coming.0.news.notify_all();
    }
}

/// Belongs to a player. Nothing of it waits any more once this is gone.
pub struct Leash(Reader);

impl Drop for Leash {
    fn drop(&mut self) {
        self.0.reach.left.store(true, Relaxed);
        self.0.wake();
    }
}

/// For the tests of whoever has a player.
#[cfg(any(test, feature = "fixtures"))]
pub mod fixtures {
    use super::*;
    use std::{env, fs, path::PathBuf, process, sync::mpsc, thread, time::Duration};

    pub(crate) struct Place(pub PathBuf);

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    pub(super) fn place(name: &str) -> Place {
        let place = format!("aulora-coming-{}-{name}", process::id());
        Place(env::temp_dir().join(place))
    }

    pub(crate) fn coming(name: &str, size: usize, part: u64) -> (Coming, Place) {
        let place = place(name);
        let copy = LocalCopy::begin(&place.0).unwrap();
        (Coming::new(copy, size as u64, part).unwrap(), place)
    }

    pub(crate) fn put(coming: &Coming, bytes: &[u8], from: u64) {
        let part = coming.0.part as usize;
        let own = &bytes[from as usize..];
        coming.put(from, &own[..part.min(own.len())]).unwrap();
    }

    #[cfg(test)]
    pub(crate) fn until(what: impl Fn() -> bool) {
        for _ in 0..4_000 {
            if what() {
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("it never happens");
    }

    /// Runs `plays` while the parts of this file come one after the other, in the order in
    /// which they are asked for.
    pub fn while_it_comes<T: Send + 'static>(
        name: &str,
        bytes: &[u8],
        part: u64,
        plays: impl FnOnce(Reader) -> T + Send + 'static,
    ) -> T {
        while_it_slowly_comes(name, bytes, (part, Duration::from_millis(5)), plays)
    }

    /// The same if each part takes this long.
    pub fn while_it_slowly_comes<T: Send + 'static>(
        name: &str,
        bytes: &[u8],
        (part, pause): (u64, Duration),
        plays: impl FnOnce(Reader) -> T + Send + 'static,
    ) -> T {
        let (coming, _place) = coming(name, bytes.len(), part);
        let (reader, leash) = coming.open();
        let (says, said) = mpsc::channel();
        thread::spawn(move || says.send(plays(reader)));
        while let Some(from) = coming.next() {
            thread::sleep(pause);
            put(&coming, bytes, from);
        }
        let said = said.recv_timeout(Duration::from_secs(60));
        drop(leash);
        said.expect("it still waits, although all of it is here")
    }
}

#[cfg(test)]
mod tests {
    use super::{
        fixtures::{coming, put, until, while_it_comes},
        *,
    };
    use crate::samples;
    use std::thread;

    #[test]
    fn what_somebody_waits_for_comes_first() {
        let bytes: Vec<u8> = (0..10).collect();
        let (coming, _place) = coming("first", bytes.len(), 4);
        assert_eq!((coming.next(), coming.done()), (Some(0), 0));
        let (reader, _leash) = coming.open();
        let reads = thread::spawn(move || {
            let mut into = [0; 4];
            let count = reader.fill(7, &mut into).unwrap();
            (count, into)
        });
        until(|| coming.next() == Some(4));
        put(&coming, &bytes, 4);
        until(|| coming.next() == Some(8));
        put(&coming, &bytes, 8);
        // Only so much is left of the file.
        assert_eq!(reads.join().unwrap(), (3, [7, 8, 9, 0]));
        // Then the rest, from the beginning again.
        assert_eq!((coming.next(), coming.done()), (Some(0), 6));
        assert!(coming.finish("wav").is_err());
        put(&coming, &bytes, 0);
        assert_eq!((coming.next(), coming.is_whole()), (None, true));
        let copy = coming.finish("wav").unwrap();
        assert_eq!(std::fs::read(copy.path()).unwrap(), bytes);
        // A player that has begun with the parts goes on with them.
        let mut into = [0; 2];
        assert_eq!(coming.open().0.fill(3, &mut into).unwrap(), 2);
        assert_eq!(into, [3, 4]);
    }

    #[test]
    fn only_parts_of_the_file_are_taken() {
        let (coming, _place) = coming("parts", 10, 4);
        for (from, count) in [(0, 3), (1, 4), (8, 4), (12, 0), (4, 5)] {
            let taken = coming.put(from, &vec![0; count]);
            assert_eq!(taken.is_err(), (from, count) != (12, 0), "{from}, {count}");
        }
        assert_eq!(coming.done(), 0);
    }

    /// Whoever looks for it in the folder finds nothing, from the first part on.
    #[cfg(unix)]
    #[test]
    fn a_copy_without_a_name_is_read_all_the_same() {
        let bytes: Vec<u8> = (0..10).collect();
        let place = fixtures::place("nameless");
        let coming = Coming::nameless(&place.0, 10, 4).unwrap();
        let is_empty = || std::fs::read_dir(&place.0).unwrap().next().is_none();
        assert!(is_empty());
        for from in [4, 0, 8] {
            put(&coming, &bytes, from);
        }
        assert!(is_empty() && coming.is_whole());
        let mut into = [0; 10];
        assert_eq!(coming.open().0.fill(0, &mut into).unwrap(), 10);
        assert!(into[..] == bytes[..]);
        // It has nothing that could get an ending.
        assert!(coming.finish("wav").is_err());
        assert!(coming == coming.clone());
    }

    #[test]
    fn nobody_waits_for_what_never_comes() {
        let (coming, _place) = coming("never", 10, 4);
        let waits = |reader: Reader| thread::spawn(move || reader.fill(0, &mut [0; 1]).is_err());
        // The player has gone.
        let (reader, leash) = coming.open();
        let gone = waits(reader);
        until(|| !lock(&coming.0.parts).wanted.is_empty());
        drop(leash);
        assert!(gone.join().unwrap());
        // Somebody has chosen another place.
        let (reader, _leash) = coming.open();
        let turned = waits(reader.clone());
        until(|| !lock(&coming.0.parts).wanted.is_empty());
        reader.turn();
        assert!(turned.join().unwrap());
        // The connection doesn't come back.
        let cut = waits(reader);
        until(|| !lock(&coming.0.parts).wanted.is_empty());
        coming.cut();
        assert!(cut.join().unwrap());
        assert!(lock(&coming.0.parts).wanted.is_empty());
    }

    #[test]
    fn a_film_is_known_before_all_of_it_is_here() {
        const PART: usize = 64 * 1024;
        let film = samples::long_film(4 * PART);
        let (coming, _place) = coming("film", film.len(), PART as u64);
        assert_eq!(coming.look_at(), Ok(None));
        assert_eq!(coming.next(), Some(0));
        put(&coming, &film, 0);
        // What describes it stands at its end.
        assert_eq!(coming.look_at(), Ok(None));
        let end = coming.next().unwrap();
        assert!(end as usize + PART >= film.len(), "{end}");
        put(&coming, &film, end);
        let kind = coming.look_at().unwrap().unwrap();
        assert_eq!((kind.ending, kind.is_film), ("mp4", true));
        assert_eq!(
            (coming.next(), coming.is_whole()),
            (Some(PART as u64), false)
        );

        let list = b"#EXTM3U\nhttps://example.org/a.ts\n";
        let (coming, _place) = fixtures::coming("list", list.len(), PART as u64);
        put(&coming, list, 0);
        assert_eq!(coming.look_at(), Err(Refused::Unknown));
    }

    #[test]
    fn a_film_does_not_pass_for_sound_because_its_tracks_come_late() {
        const PART: usize = 64 * 1024;
        let film = samples::webm(Some(b"V_VP9"), samples::List::After(3 * PART));
        let (coming, _place) = coming("webm", film.len(), PART as u64);
        put(&coming, &film, 0);
        assert_eq!(coming.look_at(), Ok(None));
        // The one with the list comes next, and not all before it.
        assert_eq!(coming.next(), Some(3 * PART as u64));
        put(&coming, &film, 3 * PART as u64);
        let kind = coming.look_at().unwrap().unwrap();
        assert_eq!((kind.ending, kind.is_film), ("webm", true));
    }

    #[test]
    fn some_sounds_begin_with_their_end_where_the_player_needs_it() {
        // As in the apps, the first part is more than enough to know what it is.
        const PART: u64 = 64 * 1024;
        let mut sound = samples::silence();
        sound.resize(4 * PART as usize + 1, 0);
        for (avfoundation, next) in [(false, PART), (true, 4 * PART)] {
            let (coming, _place) = coming("end", sound.len(), PART);
            put(&coming, &sound, 0);
            let kind = coming.look_for(avfoundation).unwrap();
            assert_eq!((kind.is_none(), coming.next()), (avfoundation, Some(next)));
            put(&coming, &sound, 4 * PART);
            let kind = coming.look_for(avfoundation).unwrap().unwrap();
            assert_eq!((kind.ending, coming.is_whole()), ("wav", false));
            // After the last one the others come from the beginning.
            assert_eq!(coming.next(), Some(PART));
        }
    }

    #[test]
    fn a_file_is_read_whole_while_it_comes() {
        let sound = samples::silence();
        let size = sound.len();
        let read = while_it_comes("whole", &sound, 1_000, move |reader| {
            // From its end, as a player that looks for the description.
            let mut end = [0; 10];
            reader.fill(size as u64 - 10, &mut end).unwrap();
            let mut all = vec![0; size + 1];
            let count = reader.fill(0, &mut all).unwrap();
            all.truncate(count);
            all
        });
        assert!(read == sound);
    }
}
