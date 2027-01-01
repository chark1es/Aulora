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
    time::Duration,
};

use aulora_account::Bytes;
use aulora_api::attachments::{PART, Variant};
use aulora_conversation::Part;
use aulora_drive::{Finding, Take};
use aulora_media_kind::{Coming, Kind};
pub use aulora_settings::Picture;

use crate::{
    copies::{self, Copies, Kept},
    crew::{Crew, Piece, Pulse},
    drive::{self, Copied, Copying},
    files::{Chore, Lost, Read},
    playing::{self, Came, Track},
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
    /// Another part of a film or a sound is there, or why no player gets it. Hand it to
    /// [`Client::loaded_track`](crate::Client::loaded_track).
    Track {
        account: u64,
        load: u64,
        what: Result<Came, String>,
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

/// For whom someone chose a file, and when. Another app can hand it over long after they have
/// signed out, and then it is for nobody. See [`Helper::whose`].
#[derive(Clone, Debug)]
pub struct Whose {
    owner: String,
    /// How often they had signed out before.
    clears: u64,
}

/// Whether a file with this number stays as it is, because it goes to Drive. An app keeps its
/// name, its kind, and everything that it says about itself. Only a HEIC of an iPhone's photo
/// library becomes a JPEG, because Drive can't show it.
pub fn is_original(file: u64) -> bool {
    drive::is_file(file)
}

pub struct Helper {
    orders: Sender<Order>,
    copies: Arc<Copies>,
    /// Those of files that go to Drive.
    originals: Arc<Copies>,
    desk: Arc<Desk<Done>>,
    events: Receiver<Done>,
    /// For all the files that somebody chooses.
    crew: Crew,
}

/// So many files that somebody chose are opened and copied at the same time.
const AT_ONCE: usize = 4;
/// If nothing of a file has come for so long, the app that has it hangs.
const PATIENCE: Duration = Duration::from_secs(120);

/// What another app hands over. Each part that comes says that it doesn't hang.
struct Moving {
    stream: Box<dyn Stream + Send>,
    pulse: Pulse,
}

impl Stream for Moving {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let count = self.stream.read(into)?;
        if self.pulse.moves() {
            Ok(count)
        } else {
            Err(ErrorKind::TimedOut.into())
        }
    }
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
            playing: HashMap::new(),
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
            crew: Crew::new("copy", AT_ONCE, PATIENCE),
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
    /// the same, and whether it can be sent is decided afterwards.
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
        let whose = self.whose(file, owner);
        let temporary = match &source {
            Source::File(path) | Source::Picture(path, _) => Some(path.clone()),
            Source::Stream(_) => None,
        };
        let open = move || Ok(source);
        self.copy((account, file), whose, open, temporary, most, random);
    }

    /// Does something for a file in another thread. `tell` gets what came of it there, or nothing
    /// if it broke off, hangs, or could never begin. Files that somebody chose wait for each
    /// other, because they can be many and large, so say its number if it is for one. Those for
    /// messages and cards go ahead of those for Drive. Everything else has a thread of its own.
    ///
    /// `late` gets what is done after `tell` has heard that it hangs. Nobody waits for that any more,
    /// so a file that was made goes there.
    pub fn apart<T: 'static>(
        &self,
        file: Option<u64>,
        work: impl FnOnce() -> T + Send + 'static,
        tell: impl FnOnce(Option<T>) + Send + 'static,
        late: impl FnOnce(T) + Send + 'static,
    ) {
        self.begin(file, Piece::new(|_| work(), tell, late));
    }

    fn begin(&self, file: Option<u64>, piece: Piece) {
        match file {
            Some(file) if is_original(file) => self.crew.give(piece),
            Some(_) => self.crew.give_first(piece),
            None => piece.run(),
        }
    }

    fn copies(&self, file: u64) -> &Arc<Copies> {
        if is_original(file) {
            &self.originals
        } else {
            &self.copies
        }
    }

    /// Call it when someone chooses a file, if [`Helper::take_for`] can only come later.
    pub fn whose(&self, file: u64, owner: String) -> Whose {
        let clears = self.copies(file).clears(&owner);
        Whose { owner, clears }
    }

    /// The same as [`Helper::take`]. `open` gets the file in the other thread, only once there is
    /// time to copy it. If they have signed out since they chose it, nothing is copied, and a
    /// temporary file goes.
    pub fn take_for(
        &self,
        (account, file): (u64, u64),
        whose: Whose,
        open: impl FnOnce() -> Result<Source, Lost> + Send + 'static,
        most: Option<u64>,
        random: [u8; 16],
    ) {
        self.copy((account, file), whose, open, None, most, random);
    }

    /// `temporary` is a file that goes even if nothing is ever done with it.
    fn copy(
        &self,
        (account, file): (u64, u64),
        whose: Whose,
        open: impl FnOnce() -> Result<Source, Lost> + Send + 'static,
        temporary: Option<PathBuf>,
        most: Option<u64>,
        random: [u8; 16],
    ) {
        let is_original = is_original(file);
        let (copies, desk) = (self.copies(file).clone(), self.desk.clone());
        let Whose { owner, clears } = whose;
        let (late, whose) = (copies.clone(), owner.clone());
        let copy = move |source: Source, pulse: &Pulse| -> Result<Kept, Lost> {
            let is_theirs = copies.clears(&owner) == clears;
            let copy = match source {
                Source::File(path) | Source::Picture(path, _) if !is_theirs => {
                    let _ = fs::remove_file(path);
                    Err(ErrorKind::NotFound.into())
                }
                Source::Stream(_) if !is_theirs => Err(ErrorKind::NotFound.into()),
                Source::Stream(stream) => {
                    let most = most.unwrap_or(LARGEST_STREAM);
                    let pulse = pulse.clone();
                    copies.take(&owner, Moving { stream, pulse }, most, random)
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
            let kept = copy.map_err(|error| lost(&error))?;
            if copies.clears(&owner) == clears {
                return Ok(kept);
            }
            // Someone signed out while it was being copied.
            copies.free(&owner, &kept.source);
            Err(Lost::Unreadable)
        };
        let work = move |pulse: &Pulse| -> Result<Kept, Lost> { copy(open()?, pulse) };
        let tell = move |copy: Option<Result<Kept, Lost>>| {
            if let Some(path) = temporary.filter(|_| copy.is_none()) {
                let _ = fs::remove_file(path);
            }
            desk.tell(Done::Taken {
                account,
                file,
                copy: copy.unwrap_or(Err(Lost::Unreadable)),
            });
        };
        // The person has read that it didn't work.
        let late = move |copy: Result<Kept, Lost>| {
            if let Ok(kept) = copy {
                late.free(&whose, &kept.source);
            }
        };
        self.begin(Some(file), Piece::new(work, tell, late));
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

/// Why there is no copy, for somebody to read.
pub fn lost(error: &io::Error) -> Lost {
    match error.kind() {
        ErrorKind::FileTooLarge => Lost::TooLarge,
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => Lost::Full,
        _ => Lost::Unreadable,
    }
}

/// Something of which a part is there.
struct Writing {
    owner: String,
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
            Goal::File | Goal::Hand => {
                let folder = loads.join(&owner);
                fs::create_dir_all(&folder)?;
                let path = folder.join(format!("{account}-{load}"));
                Into::File(File::create(&path)?, path)
            }
        };
        Ok(Self {
            owner,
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

/// A film or a sound whose parts are still coming. It has no name on the disk, so nothing is left
/// of it once nobody plays it, also after a crash.
struct Playing {
    owner: String,
    coming: Coming,
    /// What is in it, once that is known.
    kind: Option<Kind>,
}

impl Playing {
    fn new(loads: &Path, owner: String, size: u64) -> io::Result<Self> {
        Ok(Self {
            coming: Coming::nameless(&loads.join(&owner), size, PART)?,
            owner,
            kind: None,
        })
    }

    fn take(&mut self, from: u64, bytes: &[u8]) -> Result<Came, String> {
        self.coming.put(from, bytes).map_err(|error| {
            let is_wrong = error.kind() == ErrorKind::InvalidData;
            if is_wrong { CUT } else { NO_ROOM }
        })?;
        if self.kind.is_none() {
            self.kind = self.coming.look_at().map_err(playing::why)?;
        }
        Ok(Came {
            track: self.kind.clone().map(|kind| Track {
                coming: self.coming.clone(),
                kind,
                is_second: false,
            }),
            done: self.coming.done(),
            next: self.coming.next(),
        })
    }
}

struct Worker {
    copies: Arc<Copies>,
    originals: Arc<Copies>,
    loads: PathBuf,
    /// By account and number.
    writing: HashMap<(u64, u64), Writing>,
    /// The same for what a player gets.
    playing: HashMap<(u64, u64), Playing>,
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
                } => match Writing::new(&self.loads, account, load, owner, goal) {
                    Ok(writing) => {
                        self.writing.insert((account, load), writing);
                    }
                    Err(_) => self.fail(account, load, NO_ROOM.into()),
                },
                Order::Drop { account, load } => {
                    if let Some(writing) = self.writing.remove(&(account, load)) {
                        writing.give_up();
                    }
                    if let Some((_, path)) = self.held.remove(&(account, load)) {
                        let _ = fs::remove_file(path);
                    }
                }
                // Only what is in this folder is ours to delete.
                Order::Forget(path) if path.starts_with(&self.loads) => {
                    let _ = fs::remove_file(path);
                }
                Order::Forget(_) => {}
            }
        }
    }

    fn loaded(&self, (account, load): (u64, u64), what: Result<Loaded, String>) {
        self.desk.tell(Done::Loaded {
            account,
            load,
            what,
        });
    }

    fn fail(&self, account: u64, load: u64, why: String) {
        self.loaded((account, load), Err(why));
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
            Chore::Part { account, part } => {
                if self.playing.contains_key(&(account, part.load)) {
                    self.play(account, part);
                } else {
                    self.write(account, part);
                }
            }
            Chore::Fetch {
                account,
                load,
                owner,
                size,
            } => match Playing::new(&self.loads, owner, size) {
                Ok(playing) => {
                    self.playing.insert((account, load), playing);
                }
                Err(_) => self.desk.tell(Done::Track {
                    account,
                    load,
                    what: Err(NO_ROOM.into()),
                }),
            },
            Chore::Drop { account, load } => {
                if let Some(playing) = self.playing.remove(&(account, load)) {
                    playing.coming.cut();
                }
            }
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
                self.playing.retain(|_, playing| {
                    let is_other = playing.owner != owner;
                    if !is_other {
                        // Whoever waits for the rest is let go.
                        playing.coming.cut();
                    }
                    is_other
                });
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

    /// A part for a player. Once the last one is here, only the player still has the copy.
    fn play(&mut self, account: u64, part: Part) {
        let load = part.load;
        let Some(mut playing) = self.playing.remove(&(account, load)) else {
            return;
        };
        let what = part.bytes.and_then(|b| playing.take(part.from, &b.0));
        match &what {
            Ok(came) if came.next.is_some() => {
                self.playing.insert((account, load), playing);
            }
            Ok(_) => {}
            // A player can wait for it already.
            Err(_) => playing.coming.cut(),
        }
        self.desk.tell(Done::Track {
            account,
            load,
            what,
        });
    }

    fn write(&mut self, account: u64, part: Part) {
        let load = part.load;
        // Nobody waits for it any more.
        let Some(mut writing) = self.writing.remove(&(account, load)) else {
            return;
        };
        let written = part.bytes.and_then(|b| writing.write(part.from, &b.0));
        if let Err(why) = written {
            writing.give_up();
            self.fail(account, load, why);
        } else if part.is_last {
            let owner = writing.is_looked_at.then(|| writing.owner.clone());
            match (writing.done(), owner) {
                (Loaded::File(path), Some(owner)) => self.look((account, load), owner, path),
                (what, _) => self.loaded((account, load), Ok(what)),
            }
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
        sync::atomic::{AtomicUsize, Ordering::SeqCst},
        time::Instant,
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
        struct Slow {
            began: Sender<()>,
            goes_on: Receiver<()>,
            /// Another file for the same account can have made the folder again meanwhile.
            again: Option<PathBuf>,
        }
        impl Stream for Slow {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                let _ = self.began.send(());
                let _ = self.goes_on.recv();
                if let Some(part) = &self.again {
                    fs::create_dir_all(part.parent().unwrap())?;
                    fs::write(part, "later")?;
                }
                Ok(0)
            }
        }
        let phone = Phone::new("late");
        let helper = phone.helper();
        let source = "01".repeat(16);
        // The number of a file for a message, and that of one for Drive.
        for (file, folder) in [(2, "copies"), (1 << 62, "copies-drive")] {
            let path = phone.0.join(folder).join(MIRA).join(&source);
            let half = path.with_extension("part");
            for again in [None, Some(half.clone())] {
                let (began, begins) = channel();
                let (go_on, goes_on) = channel();
                let slow = Slow {
                    began,
                    goes_on,
                    again,
                };
                let slow = Source::Stream(Box::new(slow));
                helper.take((1, file), MIRA.into(), slow, None, [1; 16]);
                // Its folder is there now. If it went before that, the copy would fail at once.
                begins.recv().unwrap();
                helper.carry_out(Chore::Clear { owner: MIRA.into() });
                // Answered in order, so the account is gone by then.
                helper.collect((1, 5), MIRA.into(), Goal::Memory);
                helper.carry_out(part(0, b"", true));
                assert!(matches!(wait(&helper), Done::Loaded { .. }));
                assert!(!half.exists());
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
                assert!(!path.exists() && !half.exists());
            }
        }
    }

    #[test]
    fn a_choice_from_before_signing_out_brings_nothing_back() {
        let phone = Phone::new("before");
        let helper = phone.helper();
        let source = |name: &str| {
            let path = phone.0.join(name);
            fs::write(&path, "a private letter").unwrap();
            path
        };
        for (file, folder) in [(2, "copies"), (1 << 62, "copies-drive")] {
            // Someone chose it, and the app that has it takes its time.
            let whose = helper.whose(file, MIRA.into());
            let again = whose.clone();
            helper.carry_out(Chore::Clear { owner: MIRA.into() });
            // Answered in order, so everything of the account is gone by then.
            helper.collect((1, 5), MIRA.into(), Goal::Memory);
            helper.carry_out(part(0, b"", true));
            assert!(matches!(wait(&helper), Done::Loaded { .. }));
            // Now it comes: from the other app, or as something that this one made of it.
            let (made, photo) = (source("made"), source("photo"));
            let late = [
                (Source::Stream(Box::new(&b"a private letter"[..])), whose),
                (Source::File(made.clone()), again.clone()),
                (Source::Picture(photo.clone(), b"small".to_vec()), again),
            ];
            for (late, whose) in late {
                helper.take_for((1, file), whose, move || Ok(late), None, [1; 16]);
                let copy = Err(Lost::Unreadable);
                let taken = Done::Taken {
                    account: 1,
                    file,
                    copy,
                };
                assert_eq!(wait(&helper), taken);
                assert!(!phone.0.join(folder).join(MIRA).exists());
            }
            assert!(!made.exists() && !photo.exists());
            // Whoever signs in again can choose one.
            let whose = helper.whose(file, MIRA.into());
            let letter = Source::Stream(Box::new(&b"a letter"[..]));
            helper.take_for((1, file), whose, move || Ok(letter), None, [1; 16]);
            assert!(matches!(wait(&helper), Done::Taken { copy: Ok(_), .. }));
        }
    }

    /// Each of them can be a file that a slow app hands over, and stays open while it is copied.
    #[test]
    fn hundreds_of_files_are_opened_a_few_at_a_time() {
        const ALL: u64 = 200;
        /// It is empty, and says how many of them there are.
        struct Open(Arc<AtomicUsize>);
        impl Stream for Open {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                // Long enough for all the others to come too, if they may.
                thread::sleep(Duration::from_millis(5));
                Ok(0)
            }
        }
        impl Drop for Open {
            fn drop(&mut self) {
                self.0.fetch_sub(1, SeqCst);
            }
        }
        // Those for Drive, for a card, and for messages.
        for (name, first) in [("many", 1 << 62), ("card", (1 << 40) + 1), ("chat", 1)] {
            let phone = Phone::new(name);
            let helper = phone.helper();
            let (open, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
            for at in 0..ALL {
                let file = first + at;
                let whose = helper.whose(file, MIRA.into());
                let (open, most) = (open.clone(), most.clone());
                let opens = move || {
                    most.fetch_max(open.fetch_add(1, SeqCst) + 1, SeqCst);
                    Ok(Source::Stream(Box::new(Open(open))))
                };
                let mut random = [0; 16];
                random[..8].copy_from_slice(&at.to_be_bytes());
                helper.take_for((1, file), whose, opens, None, random);
            }
            let end = Instant::now() + Duration::from_secs(20);
            let mut done = 0_u64;
            while done < ALL {
                assert!(Instant::now() < end, "only {done} are copied");
                thread::sleep(Duration::from_millis(2));
                for one in helper.events() {
                    // Only Drive has to take an empty one. Here it counts how many there are at once.
                    let is_copied = matches!(one, Done::Taken { copy: Ok(_), .. });
                    assert!(is_copied || name != "many", "{one:?}");
                    done += 1;
                }
            }
            let most = most.load(SeqCst);
            assert!((1..=AT_ONCE).contains(&most), "{most} at once for {name}");
        }
    }

    /// It gives a part, and then nothing more until the other end is gone.
    struct Hangs(bool, Receiver<()>);

    impl Stream for Hangs {
        fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
            if std::mem::replace(&mut self.0, true) {
                let _ = self.1.recv();
            }
            into[0] = 7;
            Ok(1)
        }
    }

    #[test]
    fn an_app_that_hangs_holds_up_no_other_file_for_drive() {
        let phone = Phone::new("hangs");
        let mut helper = phone.helper();
        helper.crew = Crew::new("copy", 1, Duration::from_secs(1));
        let (goes, hangs) = channel();
        let first = 1 << 62;
        let slow = Source::Stream(Box::new(Hangs(false, hangs)));
        helper.take((1, first), MIRA.into(), slow, None, [1; 16]);
        let letter = Source::Stream(Box::new(&b"a letter"[..]));
        helper.take((1, first + 1), MIRA.into(), letter, None, [2; 16]);
        let taken = Done::Taken {
            account: 1,
            file: first,
            copy: Err(Lost::Unreadable),
        };
        let (mut is_lost, mut is_copied) = (false, false);
        let end = Instant::now() + Duration::from_secs(20);
        while !(is_lost && is_copied) {
            assert!(Instant::now() < end, "lost: {is_lost}, copied: {is_copied}");
            thread::sleep(Duration::from_millis(2));
            for done in helper.events() {
                if done == taken {
                    is_lost = true;
                } else {
                    let Done::Taken { file, copy, .. } = done else {
                        panic!("{done:?}")
                    };
                    assert_eq!((file, copy.is_ok()), (first + 1, true));
                    is_copied = true;
                }
            }
        }
        // It goes on after all. Nobody hears of it again, and nothing of it stays.
        drop(goes);
        let half = phone
            .0
            .join("copies-drive")
            .join(MIRA)
            .join("01".repeat(16));
        while half.with_extension("part").exists() {
            assert!(Instant::now() < end, "it is still being copied");
            thread::sleep(Duration::from_millis(2));
        }
        assert!(!half.exists());
        assert!(helper.events().is_empty());
    }

    /// Such as the conversion of a photo that the camera has just taken.
    #[test]
    fn a_file_that_is_made_after_nobody_waits_for_it_goes() {
        const SOON: Duration = Duration::from_secs(20);
        let phone = Phone::new("late-apart");
        let mut helper = phone.helper();
        helper.crew = Crew::new("copy", 1, Duration::from_millis(100));
        let into = phone.0.join("shot");
        let (goes_on, waits) = channel::<()>();
        let (tells, told) = channel();
        let (frees, freed) = channel();
        let made = into.clone();
        helper.apart(
            Some(1),
            move || {
                // Until the test lets go of the other end.
                let _ = waits.recv();
                fs::write(&made, b"a photo").unwrap();
                made
            },
            move |made: Option<PathBuf>| tells.send(made.is_some()).unwrap(),
            move |made: PathBuf| {
                let was_there = made.exists();
                fs::remove_file(made).unwrap();
                frees.send(was_there).unwrap();
            },
        );
        assert_eq!(told.recv_timeout(SOON), Ok(false), "it hangs");
        assert!(!into.exists(), "there is nothing to delete yet");
        drop(goes_on);
        assert_eq!(freed.recv_timeout(SOON), Ok(true));
        assert!(!into.exists());
        // Nobody hears of it a second time.
        assert!(told.recv().is_err());
    }

    #[test]
    fn drive_gets_a_large_photo_of_a_phone_byte_for_byte() {
        use crate::photos::{SECRET, boxed, heic, holds};
        const MIB: usize = 1 << 20;
        let phone = Phone::new("heic");
        let helper = phone.helper();
        let mut photo = heic(b"heic", b"hvc1");
        // More than one part of an upload.
        let rest = vec![7_u8; 5 * MIB];
        photo.extend(boxed(b"free", &[&rest]));
        let file = 1 << 62;
        assert!(is_original(file) && !is_original(2));
        let picked = phone.0.join("IMG_0001.HEIC");
        fs::write(&picked, &photo).unwrap();
        // Android hands it over as a stream, and an iPhone as a file.
        let stream = Source::Stream(Box::new(io::Cursor::new(photo.clone())));
        for (name, source) in [(1, stream), (2, Source::File(picked))] {
            helper.take((1, file), MIRA.into(), source, None, [name; 16]);
            let Done::Taken { copy: Ok(kept), .. } = wait(&helper) else {
                panic!("no copy")
            };
            assert!(!kept.asks);
            assert_eq!(kept.size, photo.len() as u64);
            let read = || {
                let mut all = vec![];
                for from in (0..kept.size).step_by(4 * MIB) {
                    let to = (from + 4 * MIB as u64).min(kept.size);
                    let part = helper.originals.read(MIRA, &kept.source, false, from..to);
                    all.extend(part.unwrap());
                }
                all
            };
            assert!(read() == photo, "it isn’t what was picked");
            // The question knows what it says, and an answer cleans the photo itself.
            let finding = helper.originals.look(MIRA, &kept.source);
            assert!(matches!(finding, Finding::Tells(_, tells) if tells.place));
            let size = helper.originals.clean(MIRA, &kept.source).unwrap();
            assert_eq!(size, kept.size);
            let clean = read();
            assert!(!holds(&clean, SECRET) && holds(&clean, b"every pixel of the photo"));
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

    /// So many bytes of a photo come late.
    const REST: usize = 20;

    /// Another app that hands a photo over a piece at a time.
    struct Pieces(Receiver<io::Result<Vec<u8>>>);

    impl Stream for Pieces {
        fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
            // It is over once nothing more can come.
            let piece = self.0.recv().unwrap_or_else(|_| Ok(vec![]))?;
            into[..piece.len()].copy_from_slice(&piece);
            Ok(piece.len())
        }
    }

    /// Takes a photo with a place that comes like this, and says what came of it.
    fn comes(helper: &Helper, file: u64, name: u8, rest: Option<io::Result<Vec<u8>>>) -> Done {
        let (hand, pieces) = channel();
        let source = Source::Stream(Box::new(Pieces(pieces)));
        helper.take((1, file), MIRA.into(), source, None, [name; 16]);
        let photo = picture(PLACE);
        hand.send(Ok(photo[..photo.len() - REST].to_vec())).unwrap();
        thread::sleep(Duration::from_millis(50));
        // Nobody hears of it before all of it is there.
        assert!(helper.events().is_empty());
        if let Some(rest) = rest {
            hand.send(rest).unwrap();
        }
        drop(hand);
        wait(helper)
    }

    /// The number of a file for a message, and that of one for Drive.
    const BOTH: [u64; 2] = [2, 1 << 62];

    #[test]
    fn a_photo_that_comes_slowly_never_goes_with_its_place_unasked() {
        let phone = Phone::new("slowly");
        let helper = phone.helper();
        let has = |bytes: &[u8], word: &[u8]| bytes.windows(word.len()).any(|own| own == word);
        let look = |source: &str| {
            let what = Copying::Look {
                account: 1,
                file: BOTH[1],
                source: source.into(),
            };
            let owner = MIRA.into();
            helper.carry_out(Chore::Copy { owner, what });
            match wait(&helper) {
                Done::Copied {
                    what: Copied::Looked { finding, .. },
                    ..
                } => finding,
                other => panic!("{other:?}"),
            }
        };
        let whole = || {
            let photo = picture(PLACE);
            Some(Ok(photo[photo.len() - REST..].to_vec()))
        };
        // The rest never comes, although the other app says that this was all.
        for (name, rest, is_whole) in [(1, whole(), true), (2, None, false)] {
            let copy = |done| match done {
                Done::Taken { copy: Ok(copy), .. } => copy,
                other => panic!("{other:?}"),
            };
            let [message, drive] = BOTH;
            let rest_again = if is_whole { whole() } else { None };
            // In a message the place goes at once. Otherwise someone is asked.
            let own = copy(comes(&helper, message, name, rest));
            assert_eq!(own.asks, !is_whole);
            let bytes = helper.copies.read(MIRA, &own.source, false, 0..own.size);
            assert_eq!(has(&bytes.unwrap(), b"GPS"), !is_whole);
            // In Drive someone is always asked.
            let own = copy(comes(&helper, drive, name, rest_again));
            match look(&own.source) {
                Finding::Tells(_, tells) => assert!(is_whole && tells.place),
                finding => assert!(!is_whole && finding == Finding::Unsure),
            }
        }
        // Without a copy nobody can say what is in it.
        assert_eq!(look(&"03".repeat(16)), Finding::Unsure);
    }

    #[test]
    fn a_photo_that_can_not_be_read_to_its_end_goes_nowhere() {
        let phone = Phone::new("breaks");
        let helper = phone.helper();
        for file in BOTH {
            let breaks = Some(Err(io::ErrorKind::BrokenPipe.into()));
            let copy = Err(Lost::Unreadable);
            let taken = Done::Taken {
                account: 1,
                file,
                copy,
            };
            assert_eq!(comes(&helper, file, 1, breaks), taken);
        }
        for copies in [&helper.copies, &helper.originals] {
            assert_eq!(copies.read(MIRA, &"01".repeat(16), false, 0..0), None);
        }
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
    fn a_player_begins_with_the_parts_that_it_needs() {
        use aulora_media_kind::samples;

        let phone = Phone::new("player");
        let helper = phone.helper();
        let film = samples::long_film(3 * PART as usize);
        let fetch = |size: usize| Chore::Fetch {
            account: 1,
            load: 5,
            owner: MIRA.into(),
            size: size as u64,
        };
        let come = || {
            let Done::Track { what, .. } = wait(&helper) else {
                panic!("no part of a track")
            };
            what
        };
        let give = |bytes: &[u8], from: u64| {
            let own = &bytes[from as usize..];
            let own = &own[..own.len().min(PART as usize)];
            helper.carry_out(part(from, own, false));
            come()
        };
        helper.carry_out(fetch(film.len()));
        // What describes it stands at its end, so that comes next.
        let first = give(&film, 0).unwrap();
        assert_eq!((first.track.is_none(), first.done), (true, PART));
        let end = first.next.unwrap();
        assert_eq!(end, 3 * PART);
        let second = give(&film, end).unwrap();
        let track = second.track.unwrap();
        assert!(track.kind.is_film);
        assert_eq!(second.next, Some(PART));
        // It plays already. Nobody finds a file of it.
        let (reader, _leash) = track.coming.open();
        let mut start = [0; 8];
        reader.fill(0, &mut start).unwrap();
        assert!(start[..] == film[..8]);
        let folder = phone.0.join("loads").join(MIRA);
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 0);
        let third = give(&film, PART).unwrap();
        assert_eq!(third.track, Some(track.clone()));
        let last = give(&film, 2 * PART).unwrap();
        assert_eq!((last.next, last.done), (None, film.len() as u64));

        // Whatever somebody called it, it is a sound.
        let sound = samples::silence();
        helper.carry_out(fetch(sound.len()));
        let kind = give(&sound, 0).unwrap().track.unwrap().kind;
        assert_eq!((kind.ending, kind.is_film), ("wav", false));
    }

    #[test]
    fn what_no_player_gets_says_why() {
        use aulora_media_kind::samples;

        let phone = Phone::new("refused");
        let helper = phone.helper();
        let fetch = |size: usize| {
            helper.carry_out(Chore::Fetch {
                account: 1,
                load: 5,
                owner: MIRA.into(),
                size: size as u64,
            });
        };
        let failed = || match wait(&helper) {
            Done::Track { what: Err(why), .. } => why,
            other => panic!("{other:?}"),
        };
        for bad in [
            samples::reference(),
            b"#EXTM3U\nhttps://example.org/a.ts".to_vec(),
        ] {
            fetch(bad.len());
            helper.carry_out(part(0, &bad, true));
            assert!(failed().contains("play"));
        }
        // The server says another size than it has.
        fetch(100);
        helper.carry_out(part(0, b"half", true));
        assert_eq!(failed(), CUT);
        // Nobody wants the rest, and what comes all the same finds nobody.
        fetch(100);
        helper.carry_out(Chore::Drop {
            account: 1,
            load: 5,
        });
        helper.carry_out(part(0, &[0; 100], true));
        // The connection breaks for good, which is said in its own words.
        fetch(100);
        helper.carry_out(Chore::Part {
            account: 1,
            part: Part {
                load: 5,
                from: 0,
                bytes: Err("The server is gone.".into()),
                is_last: true,
            },
        });
        assert_eq!(failed(), "The server is gone.");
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
