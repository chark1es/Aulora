//! Does what files in messages need from the disk, away from the main thread: each [`Chore`],
//! copies of what someone picked, and what is loaded. [`Helper::carry_out`] only passes work
//! on, and [`Helper::events`] takes what is done.

use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, ErrorKind, Read as Stream, Write as _},
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{Receiver, Sender, channel},
    },
    thread,
};

use aulora_account::Bytes;
use aulora_api::attachments::Variant;
use aulora_conversation::Part;
use aulora_drive::{Finding, Take};
pub use aulora_settings::Picture;

use crate::{
    copies::{self, Copies, Kept},
    drive::{self, Copied, Copying},
    files::{Chore, Lost, Read},
    playing::Track,
    stores::Desk,
};

/// How much of a stream is copied while nobody knows what the server takes. It is only there
/// so that one without an end doesn't fill the phone.
const LARGEST_STREAM: u64 = 4 * 1024 * 1024 * 1024;
/// Of something that is loaded into the memory, such as a small picture.
const LARGEST: usize = 16 * 1024 * 1024;
const TOO_LARGE: &str = "This picture is too large.";
const NO_ROOM: &str = "This phone has no room for it.";
const UNREADABLE: &str = "This picture can’t be read. Choose another one.";
const CUT: &str = "It didn’t arrive in one piece. Try again.";
const STAYED: &str = "The file didn’t leave Aulora.";

/// What someone picked, for [`Helper::take`].
pub enum Source {
    /// Another app hands it over. Reading it can take a while.
    Stream(Box<dyn Stream + Send>),
    /// A temporary file of this app, which is deleted once it is copied.
    File(PathBuf),
    /// The same for a picture, with the small one that the app made of it. Tell its size as
    /// `thumbnail_size` to [`Client::picked`](crate::Client::picked).
    Picture(PathBuf, Vec<u8>),
}

/// Where something that is loaded goes, for [`Helper::collect`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Goal {
    /// Only for something small.
    Memory,
    /// A file that the app hands to [`Helper::forget`] once it is done with it.
    File,
    /// The same for a file that leaves Aulora. A picture of Drive that says where it was taken
    /// waits for an answer first, see [`Done::Holds`].
    Hand,
    /// The same for a player. [`Chore::Fetch`] asks for it, and [`Done::Track`] brings it.
    Player,
}

#[derive(Debug, PartialEq)]
pub enum Loaded {
    Memory(Vec<u8>),
    File(PathBuf),
}

/// Something is done.
#[derive(Debug, PartialEq)]
pub enum Done {
    /// Hand it to [`Client::read`](crate::Client::read).
    Read {
        account: u64,
        read: Read,
        bytes: Option<Bytes>,
    },
    /// The name of the copy and its size, for [`Client::picked`](crate::Client::picked), or
    /// for [`Client::ask_about`](crate::Client::ask_about) if it `asks`. Or why there is none,
    /// for [`Client::lost`](crate::Client::lost).
    Taken {
        account: u64,
        file: u64,
        copy: Result<Kept, Lost>,
    },
    /// Hand it to [`Client::copied`](crate::Client::copied).
    Copied { account: u64, what: Copied },
    /// Call [`Client::wrote`](crate::Client::wrote).
    Wrote { account: u64, load: u64 },
    /// All of it is there, and it may not leave yet. Call
    /// [`Client::ask_before_handing`](crate::Client::ask_before_handing). After the answer comes
    /// [`Done::Loaded`], or this again if the place couldn't be taken out.
    Holds {
        account: u64,
        load: u64,
        can_clean: bool,
    },
    /// All of it is there, or why it isn't. Nothing more comes for this number.
    Loaded {
        account: u64,
        load: u64,
        what: Result<Loaded, String>,
    },
    /// A film or a sound is there and can go to a player, or why not. Hand it to
    /// [`Client::loaded_track`](crate::Client::loaded_track).
    Track {
        account: u64,
        load: u64,
        what: Result<Track, String>,
    },
}

enum Order {
    Chore(Chore),
    Collect {
        account: u64,
        load: u64,
        owner: String,
        goal: Goal,
    },
    Drop {
        account: u64,
        load: u64,
    },
    Forget(PathBuf),
}

pub struct Helper {
    orders: Sender<Order>,
    copies: Arc<Copies>,
    /// Those of files that go to Drive.
    originals: Arc<Copies>,
    desk: Arc<Desk<Done>>,
    events: Receiver<Done>,
}

impl Helper {
    /// `copies` and `loads` are folders of the app that nobody else uses, left out of backups.
    /// Whatever an earlier run left in `loads` goes at once, and so do the copies of every
    /// account without a store, which `has_store` tells by the store's name.
    ///
    /// `wake` is called in other threads. It asks the main thread to call [`Helper::events`]
    /// soon, and returns false if it couldn't. It has to return at once.
    pub fn start(
        copies: PathBuf,
        loads: PathBuf,
        has_store: impl Fn(&str) -> bool + Send + 'static,
        wake: impl Fn() -> bool + Send + Sync + 'static,
    ) -> io::Result<Self> {
        let (orders, received) = channel();
        let (desk, events) = Desk::new(wake);
        // Beside the others: each part deletes what it doesn't know.
        let name = copies.file_name().unwrap_or_default().to_string_lossy();
        let originals = copies.with_file_name(format!("{name}-drive"));
        let originals = Arc::new(Copies::originals(originals));
        let copies = Arc::new(Copies::new(copies));
        let worker = Worker {
            copies: copies.clone(),
            originals: originals.clone(),
            loads,
            writing: HashMap::new(),
            held: HashMap::new(),
            desk: desk.clone(),
        };
        thread::Builder::new().name("files".into()).spawn(move || {
            let _ = fs::remove_dir_all(&worker.loads);
            worker.copies.keep_owners(&has_store);
            worker.originals.keep_owners(&has_store);
            worker.serve(received);
        })?;
        Ok(Self {
            orders,
            copies,
            originals,
            desk,
            events,
        })
    }

    /// What happened since the last call, in order.
    pub fn events(&self) -> Vec<Done> {
        self.desk.taken();
        self.events.try_iter().collect()
    }

    fn order(&self, order: Order) {
        // The thread lives as long as this.
        let _ = self.orders.send(order);
    }

    pub fn carry_out(&self, chore: Chore) {
        self.order(Order::Chore(chore));
    }

    /// Copies what someone picked, for the file with this number. `owner` is
    /// [`Client::owner`](crate::Client::owner), and `most` is what
    /// [`Client::largest`](crate::Client::largest) says now. Without it the file is copied all
    /// the same, and whether it can be sent is decided afterwards. Each has a thread of its own,
    /// because another app can take its time.
    ///
    /// The copy for a message loses the place where a photo or a film was taken. One for Drive,
    /// with a number of [`Client::add_file`](crate::Client::add_file), stays as it is.
    pub fn take(
        &self,
        (account, file): (u64, u64),
        owner: String,
        source: Source,
        most: Option<u64>,
        random: [u8; 16],
    ) {
        let is_original = drive::is_file(file);
        let copies = if is_original {
            &self.originals
        } else {
            &self.copies
        };
        let (copies, desk) = (copies.clone(), self.desk.clone());
        let clears = copies.clears(&owner);
        let started = thread::Builder::new().name("copy".into()).spawn(move || {
            let copy = match source {
                Source::Stream(stream) => {
                    let most = most.unwrap_or(LARGEST_STREAM);
                    copies.take(&owner, stream, most, random)
                }
                Source::File(path) => take_file(&copies, &owner, &path, most, random),
                // Drive makes no use of a small one.
                Source::Picture(path, _) if is_original => {
                    take_file(&copies, &owner, &path, most, random)
                }
                Source::Picture(path, small) => take_file(&copies, &owner, &path, most, random)
                    .and_then(|kept| {
                        if let Err(error) = copies.add_small(&owner, &kept.source, &small) {
                            copies.free(&owner, &kept.source);
                            return Err(error);
                        }
                        Ok(kept)
                    }),
            };
            let copy = copy.map_err(|error| lost(&error)).and_then(|kept| {
                if copies.clears(&owner) == clears {
                    return Ok(kept);
                }
                // Someone signed out while it was being copied.
                copies.free(&owner, &kept.source);
                Err(Lost::Unreadable)
            });
            desk.tell(Done::Taken {
                account,
                file,
                copy,
            });
        });
        if started.is_err() {
            self.desk.tell(Done::Taken {
                account,
                file,
                copy: Err(Lost::Unreadable),
            });
        }
    }

    /// Something is being loaded under the number of [`Client::load`](crate::Client::load).
    /// Say so before the next chores, which can bring its first part.
    pub fn collect(&self, (account, load): (u64, u64), owner: String, goal: Goal) {
        self.order(Order::Collect {
            account,
            load,
            owner,
            goal,
        });
    }

    /// Nobody waits for it any more. Call [`Client::stop`](crate::Client::stop) too.
    pub fn drop_load(&self, account: u64, load: u64) {
        self.order(Order::Drop { account, load });
    }

    /// Deletes a file that was loaded.
    pub fn forget(&self, path: PathBuf) {
        self.order(Order::Forget(path));
    }
}

/// Makes a picture for someone's profile, without the place where it was taken, for
/// [`Client::portrait`](crate::Client::portrait). Call it in a thread of its own.
///
/// `redraw` makes a smaller JPEG of the same picture, with the phone's own means. That is only
/// wanted if the picture is too large, if browsers don't know it, or if it can't be cleaned.
pub fn portrait(
    name: &str,
    source: Source,
    redraw: impl FnOnce() -> Option<Vec<u8>>,
) -> Result<Picture, String> {
    let read = |stream: &mut dyn Stream| {
        let mut bytes = vec![];
        // One more tells that it is too large.
        let read = stream.take(Picture::LARGEST + 1).read_to_end(&mut bytes);
        read.map(|_| bytes).map_err(|_| UNREADABLE.to_owned())
    };
    let bytes = match source {
        Source::Stream(mut stream) => read(&mut stream),
        Source::File(path) | Source::Picture(path, _) => {
            let bytes = File::open(&path).map_err(|_| UNREADABLE.to_owned());
            let bytes = bytes.and_then(|mut file| read(&mut file));
            let _ = fs::remove_file(path);
            bytes
        }
    };
    let made = bytes.and_then(|bytes| Picture::new(name, bytes).map_err(str::to_owned));
    made.or_else(|why| {
        let redrawn = redraw().ok_or(why)?;
        Picture::new(name, redrawn).map_err(str::to_owned)
    })
}

fn take_file(
    copies: &Copies,
    owner: &str,
    path: &Path,
    most: Option<u64>,
    random: [u8; 16],
) -> io::Result<Kept> {
    // Its size is known before anything is copied.
    let copy = copies.take_file(owner, path, most.unwrap_or(u64::MAX), random);
    let _ = fs::remove_file(path);
    copy
}

fn lost(error: &io::Error) -> Lost {
    match error.kind() {
        ErrorKind::FileTooLarge => Lost::TooLarge,
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Lost::Full,
        _ => Lost::Unreadable,
    }
}

/// Something of which a part is there.
struct Writing {
    owner: String,
    goal: Goal,
    size: u64,
    /// Whether someone looks at it before it is handed over.
    is_looked_at: bool,
    into: Into,
}

enum Into {
    Memory(Vec<u8>),
    File(File, PathBuf),
}

impl Writing {
    fn new(loads: &Path, account: u64, load: u64, owner: String, goal: Goal) -> io::Result<Self> {
        let into = match goal {
            Goal::Memory => Into::Memory(vec![]),
            Goal::File | Goal::Hand | Goal::Player => {
                let folder = loads.join(&owner);
                fs::create_dir_all(&folder)?;
                let path = folder.join(format!("{account}-{load}"));
                Into::File(File::create(&path)?, path)
            }
        };
        Ok(Self {
            owner,
            goal,
            size: 0,
            is_looked_at: goal == Goal::Hand && drive::is_load(load),
            into,
        })
    }

    fn write(&mut self, from: u64, bytes: &[u8]) -> Result<(), String> {
        if from != self.size {
            return Err(CUT.into());
        }
        match &mut self.into {
            Into::Memory(data) if data.len() + bytes.len() > LARGEST => {
                return Err(TOO_LARGE.into());
            }
            Into::Memory(data) => data.extend_from_slice(bytes),
            Into::File(file, _) => file.write_all(bytes).map_err(|_| NO_ROOM.to_owned())?,
        }
        self.size += bytes.len() as u64;
        Ok(())
    }

    fn done(self) -> Loaded {
        match self.into {
            Into::Memory(data) => Loaded::Memory(data),
            Into::File(_, path) => Loaded::File(path),
        }
    }

    fn give_up(self) {
        if let Into::File(file, path) = self.into {
            drop(file);
            let _ = fs::remove_file(path);
        }
    }
}

struct Worker {
    copies: Arc<Copies>,
    originals: Arc<Copies>,
    loads: PathBuf,
    /// By account and number.
    writing: HashMap<(u64, u64), Writing>,
    /// Loaded files that wait for an answer, with the owner of each.
    held: HashMap<(u64, u64), (String, PathBuf)>,
    desk: Arc<Desk<Done>>,
}

impl Worker {
    fn serve(mut self, orders: Receiver<Order>) {
        for order in orders {
            match order {
                Order::Chore(chore) => self.carry_out(chore),
                Order::Collect {
                    account,
                    load,
                    owner,
                    goal,
                } => self.collect(account, load, owner, goal),
                Order::Drop { account, load } => self.drop_load(account, load),
                Order::Forget(path) => self.forget(&path),
            }
        }
    }

    fn collect(&mut self, account: u64, load: u64, owner: String, goal: Goal) {
        match Writing::new(&self.loads, account, load, owner, goal) {
            Ok(writing) => {
                self.writing.insert((account, load), writing);
            }
            Err(_) => self.fail((account, load), goal, NO_ROOM.into()),
        }
    }

    fn drop_load(&mut self, account: u64, load: u64) {
        if let Some(writing) = self.writing.remove(&(account, load)) {
            writing.give_up();
        }
        if let Some((_, path)) = self.held.remove(&(account, load)) {
            let _ = fs::remove_file(path);
        }
    }

    /// Only what is in this folder is ours to delete.
    fn forget(&self, path: &Path) {
        if path.starts_with(&self.loads) {
            let _ = fs::remove_file(path);
        }
    }

    fn fail(&self, (account, load): (u64, u64), goal: Goal, why: String) {
        if goal == Goal::Player {
            let what = Err(why);
            return self.desk.tell(Done::Track {
                account,
                load,
                what,
            });
        }
        self.loaded((account, load), Err(why));
    }

    /// All of it is there.
    fn finish(&mut self, (account, load): (u64, u64), writing: Writing) {
        let goal = writing.goal;
        let owner = writing.is_looked_at.then(|| writing.owner.clone());
        match (writing.done(), owner) {
            (Loaded::File(path), _) if goal == Goal::Player => {
                let what = Track::of(path.clone());
                if what.is_err() {
                    self.forget(&path);
                }
                self.desk.tell(Done::Track {
                    account,
                    load,
                    what,
                });
            }
            (Loaded::File(path), Some(owner)) => self.look((account, load), owner, path),
            (what, _) => self.loaded((account, load), Ok(what)),
        }
    }

    fn loaded(&self, (account, load): (u64, u64), what: Result<Loaded, String>) {
        self.desk.tell(Done::Loaded {
            account,
            load,
            what,
        });
    }

    /// Hands a file over, unless someone has to be asked first.
    fn look(&mut self, key: (u64, u64), owner: String, path: PathBuf) {
        let can_clean = match copies::look(&path) {
            Finding::Tells(_, tells) if tells.place => true,
            Finding::Unsure => false,
            Finding::Nothing | Finding::Tells(..) => {
                return self.loaded(key, Ok(Loaded::File(path)));
            }
        };
        self.hold(key, (owner, path), can_clean);
    }

    fn hold(&mut self, key: (u64, u64), file: (String, PathBuf), can_clean: bool) {
        self.held.insert(key, file);
        self.desk.tell(Done::Holds {
            account: key.0,
            load: key.1,
            can_clean,
        });
    }

    /// Someone has answered.
    fn hand(&mut self, key: (u64, u64), take: Take) {
        // The account can be gone meanwhile.
        let Some((owner, path)) = self.held.remove(&key) else {
            return;
        };
        match take {
            Take::AsItIs => self.loaded(key, Ok(Loaded::File(path))),
            Take::Clean if copies::take_out(&path) => self.loaded(key, Ok(Loaded::File(path))),
            // Nobody may believe that it worked.
            Take::Clean => self.hold(key, (owner, path), false),
            Take::Leave => {
                let _ = fs::remove_file(path);
                self.loaded(key, Err(STAYED.into()));
            }
        }
    }

    fn carry_out(&mut self, chore: Chore) {
        match chore {
            Chore::Read {
                account,
                owner,
                read,
            } => {
                let is_small = read.variant == Variant::Thumbnail;
                let bytes = read.bytes.clone();
                let bytes = self.copies.read(&owner, &read.source, is_small, bytes);
                self.desk.tell(Done::Read {
                    account,
                    read,
                    bytes: bytes.map(Bytes),
                });
            }
            Chore::Part { account, part } => self.write(account, part),
            Chore::Fetch {
                account,
                load,
                owner,
            } => self.collect(account, load, owner, Goal::Player),
            Chore::Drop { account, load } => self.drop_load(account, load),
            Chore::Forget { path } => self.forget(&path),
            Chore::Free { owner, source } => {
                self.copies.free(&owner, &source);
            }
            Chore::KeepOnly { owner, sources } => self.copies.keep_only(&owner, &sources),
            Chore::Copy { owner, what } => self.care_for(&owner, what),
            Chore::Hand {
                account,
                load,
                take,
            } => self.hand((account, load), take),
            Chore::Clear { owner } => {
                self.copies.clear(&owner);
                self.originals.clear(&owner);
                self.writing.retain(|_, writing| writing.owner != owner);
                self.held.retain(|_, (own, _)| *own != owner);
                // Whatever was loaded is in the clear, and was only meant for a moment.
                let _ = fs::remove_dir_all(self.loads.join(owner));
            }
        }
    }

    /// Copies for Drive.
    fn care_for(&self, owner: &str, what: Copying) {
        let originals = &self.originals;
        let (account, what) = match what {
            Copying::Read { account, read } => {
                let bytes = originals.read(owner, &read.source, false, read.bytes.clone());
                let bytes = bytes.map(Bytes);
                (account, Copied::Read { read, bytes })
            }
            Copying::Look {
                account,
                file,
                source,
            } => {
                let finding = originals.look(owner, &source);
                (account, Copied::Looked { file, finding })
            }
            Copying::Clean {
                account,
                file,
                source,
            } => {
                let size = originals.clean(owner, &source);
                (account, Copied::Cleaned { file, size })
            }
            Copying::Free(source) => {
                originals.free(owner, &source);
                return;
            }
            Copying::KeepOnly(sources) => return originals.keep_only(owner, &sources),
        };
        self.desk.tell(Done::Copied { account, what });
    }

    fn write(&mut self, account: u64, part: Part) {
        let load = part.load;
        // Nobody waits for it any more.
        let Some(mut writing) = self.writing.remove(&(account, load)) else {
            return;
        };
        let written = part.bytes.and_then(|b| writing.write(part.from, &b.0));
        if let Err(why) = written {
            let goal = writing.goal;
            writing.give_up();
            self.fail((account, load), goal, why);
        } else if part.is_last {
            self.finish((account, load), writing);
        } else {
            self.writing.insert((account, load), writing);
            self.desk.tell(Done::Wrote { account, load });
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        collections::BTreeSet,
        time::{Duration, Instant},
    };

    use super::*;

    const MIRA: &str = "0123456789abcdef";
    const THEO: &str = "fedcba9876543210";

    struct Phone(PathBuf);

    impl Phone {
        fn new(name: &str) -> Self {
            let name = format!("aulora-chores-{name}-{}", std::process::id());
            let phone = Self(std::env::temp_dir().join(name));
            fs::create_dir_all(&phone.0).unwrap();
            phone
        }

        fn helper(&self) -> Helper {
            let has_store = |owner: &str| owner == MIRA;
            Helper::start(
                self.0.join("copies"),
                self.0.join("loads"),
                has_store,
                || true,
            )
            .unwrap()
        }
    }

    impl Drop for Phone {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn wait(helper: &Helper) -> Done {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(done) = helper.events().pop() {
                return done;
            }
            assert!(Instant::now() < end, "nothing happened");
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn part(from: u64, bytes: &[u8], is_last: bool) -> Chore {
        let part = Part {
            load: 5,
            from,
            bytes: Ok(Bytes(bytes.to_vec())),
            is_last,
        };
        Chore::Part { account: 1, part }
    }

    fn loaded(what: Result<Loaded, &str>) -> Done {
        Done::Loaded {
            account: 1,
            load: 5,
            what: what.map_err(str::to_owned),
        }
    }

    const WROTE: Done = Done::Wrote {
        account: 1,
        load: 5,
    };

    #[test]
    fn a_picked_file_is_copied_and_its_temporary_one_goes() {
        let phone = Phone::new("take");
        let helper = phone.helper();
        let picked = phone.0.join("picked");
        fs::write(&picked, b"film").unwrap();
        let file = Source::File(picked.clone());
        // Nobody knows yet what the server takes.
        helper.take((1, 2), MIRA.into(), file, None, [1; 16]);
        let Done::Taken { copy: Ok(copy), .. } = wait(&helper) else {
            panic!("no copy")
        };
        assert_eq!((copy.source, copy.size), ("01".repeat(16), 4));
        assert!(!copy.asks);
        assert!(!picked.exists());
        // An endless stream ends, and a file that isn't there is said.
        let endless = Source::Stream(Box::new(io::repeat(0)));
        for (source, why) in [
            (endless, Lost::TooLarge),
            (Source::File(picked), Lost::Unreadable),
        ] {
            helper.take((1, 3), MIRA.into(), source, Some(100), [2; 16]);
            let copy = Err(why);
            let taken = Done::Taken {
                account: 1,
                file: 3,
                copy,
            };
            assert_eq!(wait(&helper), taken);
        }
    }

    #[test]
    fn signing_out_takes_the_copies_for_messages_and_those_for_drive() {
        let phone = Phone::new("both");
        let helper = phone.helper();
        let kinds = [(2, &helper.copies), (1 << 62, &helper.originals)];
        let source = "01".repeat(16);
        for (file, copies) in kinds {
            let text = Source::Stream(Box::new(&b"a letter"[..]));
            helper.take((1, file), MIRA.into(), text, None, [1; 16]);
            assert!(matches!(wait(&helper), Done::Taken { copy: Ok(_), .. }));
            assert!(copies.read(MIRA, &source, false, 0..8).is_some());
        }
        helper.carry_out(Chore::Clear { owner: MIRA.into() });
        // Answered in order, so it is done by then.
        helper.collect((1, 5), MIRA.into(), Goal::Memory);
        helper.carry_out(part(0, b"", true));
        wait(&helper);
        for (_, copies) in kinds {
            assert_eq!(copies.read(MIRA, &source, false, 0..8), None);
        }
    }

    #[test]
    fn a_copy_that_is_done_after_signing_out_goes_too() {
        /// Another app that takes its time.
        struct Slow(Receiver<()>);
        impl Stream for Slow {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                let _ = self.0.recv();
                Ok(0)
            }
        }
        let phone = Phone::new("late");
        let helper = phone.helper();
        // The number of a file for a message, and that of one for Drive.
        for file in [2, 1 << 62] {
            let (go_on, waits) = channel();
            let slow = Source::Stream(Box::new(Slow(waits)));
            helper.take((1, file), MIRA.into(), slow, None, [1; 16]);
            helper.carry_out(Chore::Clear { owner: MIRA.into() });
            // Answered in order, so the account is gone by then.
            helper.collect((1, 5), MIRA.into(), Goal::Memory);
            helper.carry_out(part(0, b"", true));
            assert!(matches!(wait(&helper), Done::Loaded { .. }));
            go_on.send(()).unwrap();
            let copy = Err(Lost::Unreadable);
            assert_eq!(
                wait(&helper),
                Done::Taken {
                    account: 1,
                    file,
                    copy
                }
            );
            for copies in [&helper.copies, &helper.originals] {
                let source = "01".repeat(16);
                assert_eq!(copies.read(MIRA, &source, false, 0..0), None);
            }
        }
    }

    /// A picture with one note. No phone has taken it.
    fn picture(note: &[u8]) -> Vec<u8> {
        let mut all = b"\x89PNG\r\n\x1a\n".to_vec();
        let parts: [(&[u8], &[u8]); 4] = [
            (b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]),
            (b"tEXt", note),
            (b"IDAT", b"pixels"),
            (b"IEND", b""),
        ];
        for (name, body) in parts {
            all.extend((body.len() as u32).to_be_bytes());
            all.extend(name);
            all.extend(body);
            // Nobody looks at the checksums.
            all.extend([0_u8; 4]);
        }
        all
    }

    const PLACE: &[u8] = b"Comment\0GPSLatitude 52.5163";
    /// The numbers of loads for Drive begin there.
    const LOAD: u64 = (1 << 62) + 5;

    /// Loads this to hand it over.
    fn hands(helper: &Helper, load: u64, bytes: &[u8]) -> Done {
        helper.collect((1, load), MIRA.into(), Goal::Hand);
        let part = Part {
            load,
            from: 0,
            bytes: Ok(Bytes(bytes.to_vec())),
            is_last: true,
        };
        helper.carry_out(Chore::Part { account: 1, part });
        wait(helper)
    }

    fn says(helper: &Helper, take: Take) -> Done {
        helper.carry_out(Chore::Hand {
            account: 1,
            load: LOAD,
            take,
        });
        wait(helper)
    }

    fn holds(can_clean: bool) -> Done {
        Done::Holds {
            account: 1,
            load: LOAD,
            can_clean,
        }
    }

    fn handed(done: Done) -> Vec<u8> {
        let Done::Loaded {
            what: Ok(Loaded::File(path)),
            ..
        } = done
        else {
            panic!("{done:?}")
        };
        fs::read(path).unwrap()
    }

    #[test]
    fn a_picture_leaves_with_its_place_only_after_someone_said_so() {
        let phone = Phone::new("hand");
        let helper = phone.helper();
        let photo = picture(PLACE);
        assert_eq!(hands(&helper, LOAD, &photo), holds(true));
        let clean = handed(says(&helper, Take::Clean));
        let has = |bytes: &[u8], word: &[u8]| bytes.windows(word.len()).any(|own| own == word);
        assert!(!has(&clean, b"GPS") && has(&clean, b"pixels"));

        assert_eq!(hands(&helper, LOAD, &photo), holds(true));
        assert_eq!(handed(says(&helper, Take::AsItIs)), photo);

        assert_eq!(hands(&helper, LOAD, &photo), holds(true));
        let stayed = Done::Loaded {
            account: 1,
            load: LOAD,
            what: Err(STAYED.into()),
        };
        assert_eq!(says(&helper, Take::Leave), stayed);
        let path = phone.0.join("loads").join(MIRA).join(format!("1-{LOAD}"));
        assert!(!path.exists());
    }

    #[test]
    fn nobody_is_asked_about_a_file_that_says_no_place() {
        let phone = Phone::new("no-place");
        let helper = phone.helper();
        let camera = picture(b"Comment\0Camera 7");
        for bytes in [&picture(b"Title\0A lake"), &camera, &b"a letter".to_vec()] {
            assert_eq!(&handed(hands(&helper, LOAD, bytes)), bytes);
        }
        // Pictures of messages were cleaned before they were sent.
        let photo = picture(PLACE);
        assert_eq!(handed(hands(&helper, 7, &photo)), photo);
    }

    #[test]
    fn a_picture_that_can_not_be_cleaned_goes_as_it_is_or_not_at_all() {
        let phone = Phone::new("unsure");
        let helper = phone.helper();
        let photo = picture(PLACE);
        let cut = &photo[..photo.len() - 20];
        assert_eq!(hands(&helper, LOAD, cut), holds(false));
        // Nobody may take it for a clean one, and it is still what it was.
        assert_eq!(says(&helper, Take::Clean), holds(false));
        assert_eq!(handed(says(&helper, Take::AsItIs)), cut);
    }

    #[test]
    fn a_picture_that_waits_for_an_answer_goes_with_its_account() {
        let phone = Phone::new("waits");
        let helper = phone.helper();
        assert_eq!(hands(&helper, LOAD, &picture(PLACE)), holds(true));
        helper.carry_out(Chore::Clear { owner: MIRA.into() });
        helper.carry_out(Chore::Hand {
            account: 1,
            load: LOAD,
            take: Take::AsItIs,
        });
        // The next thing that happens is about something else.
        let next = hands(&helper, 7, b"a letter");
        assert!(matches!(next, Done::Loaded { load: 7, .. }));
    }

    #[test]
    fn a_picture_brings_its_small_one_along() {
        let phone = Phone::new("picture");
        let helper = phone.helper();
        let picked = phone.0.join("picked");
        fs::write(&picked, b"lake").unwrap();
        let picture = Source::Picture(picked.clone(), b"small".to_vec());
        helper.take((1, 2), MIRA.into(), picture, None, [1; 16]);
        let Done::Taken { copy: Ok(copy), .. } = wait(&helper) else {
            panic!("no copy")
        };
        assert_eq!(copy.size, 4);
        assert!(!picked.exists());
        let small = helper.copies.read(MIRA, &copy.source, true, 0..5);
        assert_eq!(small.as_deref(), Some(b"small".as_slice()));
    }

    #[test]
    fn what_is_loaded_comes_together_from_its_parts() {
        let phone = Phone::new("load");
        let helper = phone.helper();
        for goal in [Goal::Memory, Goal::File, Goal::Hand] {
            helper.collect((1, 5), MIRA.into(), goal);
            helper.carry_out(part(0, b"one ", false));
            assert_eq!(wait(&helper), WROTE);
            helper.carry_out(part(4, b"two", true));
            match (goal, wait(&helper)) {
                (Goal::Memory, done) => {
                    assert_eq!(done, loaded(Ok(Loaded::Memory(b"one two".to_vec()))));
                }
                (Goal::File | Goal::Hand, done) => {
                    let Done::Loaded {
                        what: Ok(Loaded::File(path)),
                        ..
                    } = done
                    else {
                        panic!("{done:?}")
                    };
                    assert_eq!(fs::read(&path).unwrap(), b"one two");
                    helper.forget(path.clone());
                    // Nothing outside of the folder is deleted.
                    let other = phone.0.join("other");
                    fs::write(&other, b"").unwrap();
                    helper.forget(other.clone());
                    helper.collect((1, 5), MIRA.into(), Goal::Memory);
                    helper.carry_out(part(0, b"", true));
                    wait(&helper);
                    assert!(!path.exists() && other.exists());
                }
            }
        }
    }

    #[test]
    fn a_part_in_the_wrong_place_ends_it() {
        let phone = Phone::new("wrong");
        let helper = phone.helper();
        helper.collect((1, 5), MIRA.into(), Goal::File);
        helper.carry_out(part(4, b"two", true));
        assert_eq!(wait(&helper), loaded(Err(CUT)));
        assert_eq!(
            fs::read_dir(phone.0.join("loads").join(MIRA))
                .unwrap()
                .count(),
            0
        );
        // So does the server's own reason, and more than a picture may have.
        helper.collect((1, 5), MIRA.into(), Goal::Memory);
        let gone = Part {
            load: 5,
            from: 0,
            bytes: Err("Gone.".into()),
            is_last: true,
        };
        helper.carry_out(Chore::Part {
            account: 1,
            part: gone,
        });
        assert_eq!(wait(&helper), loaded(Err("Gone.")));
        helper.collect((1, 5), MIRA.into(), Goal::Memory);
        helper.carry_out(part(0, &vec![0; LARGEST + 1], true));
        assert_eq!(wait(&helper), loaded(Err(TOO_LARGE)));
    }

    #[test]
    fn signing_out_and_a_start_leave_nothing_in_the_clear() {
        let phone = Phone::new("clear");
        let (copies, loads) = (phone.0.join("copies"), phone.0.join("loads"));
        for owner in [MIRA, THEO] {
            for folder in [&copies, &loads] {
                fs::create_dir_all(folder.join(owner)).unwrap();
            }
        }
        let helper = phone.helper();
        // Orders are done one after the other, so this comes after the start.
        helper.collect((1, 5), MIRA.into(), Goal::File);
        helper.carry_out(part(0, b"film", true));
        wait(&helper);
        assert!(copies.join(MIRA).exists() && !copies.join(THEO).exists());
        assert!(loads.join(MIRA).exists() && !loads.join(THEO).exists());
        helper.carry_out(Chore::KeepOnly {
            owner: MIRA.into(),
            sources: BTreeSet::new(),
        });
        helper.carry_out(Chore::Clear { owner: MIRA.into() });
        helper.collect((1, 5), THEO.into(), Goal::Memory);
        helper.carry_out(part(0, b"", true));
        wait(&helper);
        assert!(!copies.join(MIRA).exists() && !loads.join(MIRA).exists());
    }

    #[test]
    fn a_player_gets_a_copy_with_the_right_ending_or_a_reason() {
        use aulora_media_kind::samples;

        let phone = Phone::new("player");
        let helper = phone.helper();
        let fetch = || Chore::Fetch {
            account: 1,
            load: 5,
            owner: MIRA.into(),
        };
        let play = |bytes: &[u8]| {
            helper.carry_out(fetch());
            helper.carry_out(part(0, bytes, true));
            let Done::Track { what, .. } = wait(&helper) else {
                panic!("no track")
            };
            what
        };
        let film = samples::film(b"hvc1", 1, true);
        let track = play(&film).unwrap();
        assert!(track.kind.is_film);
        assert_eq!(track.path.extension().unwrap(), "mp4");
        assert_eq!(fs::read(&track.path).unwrap(), film);
        // Whatever somebody called it, it is a sound.
        let sound = play(&samples::silence()).unwrap();
        assert_eq!((sound.kind.ending, sound.kind.is_film), ("wav", false));
        for bad in [
            samples::reference(),
            b"#EXTM3U\nhttps://example.org/a.ts".to_vec(),
        ] {
            assert!(play(&bad).unwrap_err().contains("play"));
        }
        // No player has them any more, and those without one left nothing.
        for path in [track.path.clone(), sound.path] {
            helper.carry_out(Chore::Forget { path });
        }
        helper.carry_out(fetch());
        helper.carry_out(part(0, b"half", false));
        assert_eq!(
            wait(&helper),
            Done::Wrote {
                account: 1,
                load: 5
            }
        );
        helper.carry_out(Chore::Drop {
            account: 1,
            load: 5,
        });
        // It ends with a word of its own when the bytes don't fit together.
        helper.carry_out(fetch());
        helper.carry_out(part(7, b"late", true));
        let failed = Done::Track {
            account: 1,
            load: 5,
            what: Err(CUT.into()),
        };
        assert_eq!(wait(&helper), failed);
        let left = fs::read_dir(track.path.parent().unwrap()).unwrap();
        assert_eq!(left.count(), 0);
    }

    /// A made-up photo with this between its beginning and its drawing.
    fn jpeg(notes: &[u8]) -> Vec<u8> {
        [
            &[0xff, 0xd8][..],
            notes,
            &[0xff, 0xc0, 0, 11, 8, 0, 1, 0, 1, 1, 1, 0x11, 0],
            &[0xff, 0xda, 0, 8, 1, 1, 0, 0, 63, 0],
            &[1; 9],
            &[0xff, 0xd9],
        ]
        .concat()
    }

    #[test]
    fn a_portrait_is_only_drawn_again_if_it_has_to_be() {
        let from = |bytes: &[u8]| Source::Stream(Box::new(io::Cursor::new(bytes.to_vec())));
        let good = portrait("me.jpg", from(&jpeg(&[])), || panic!("it was fine"));
        assert!(good.is_ok());
        // Nobody can tell what is in this one, and it says nothing once it is drawn again.
        let raw = b"II*\0 straight from a camera";
        let redrawn = portrait("me.dng", from(raw), || Some(jpeg(&[])));
        assert_eq!(redrawn.ok(), Picture::new("me.dng", jpeg(&[])).ok());
        let refused = portrait("me.dng", from(raw), || None);
        assert_eq!(refused, Err(Picture::UNCLEANABLE.to_owned()));
        // One that is far too large isn't read to its end.
        let large = Source::Stream(Box::new(io::repeat(1)));
        let refused = portrait("me.jpg", large, || None);
        assert_eq!(refused, Err(Picture::UNFIT.to_owned()));
    }
}
