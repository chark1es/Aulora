//! What files in messages need from iOS itself: taking what someone picked, making pictures of
//! what has arrived, and keeping the small ones. `Helper` of `aulora-screens` does everything
//! else away from the main thread.
//!
//! A picked file is only there for a moment, so it is copied first. The copies lie beside the
//! accounts' stores, are left out of backups, and go when someone signs out.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread;

use aulora_account::Bytes;
use aulora_screens::{
    Client,
    chores::{self, Done as Helped, Goal, Helper, Loaded, Picture, Source},
    copies::Kept,
    drive::Copied,
    files::{Chore, Fetched, Lost, Picked, Read},
    pictures::{Key, Pictures},
    playing::Came,
};
use aulora_storage::SqliteBackend;
use aulora_ui_uikit::turn;
use block2::RcBlock;
use objc2::rc::{Retained, Weak};
use objc2_foundation::{NSError, NSItemProvider, NSProgress, NSString, NSURL};
use objc2_ui_kit::UIImage;
use objc2_uniform_type_identifiers::UTType;

use crate::image::{self, Drawn};
use crate::look::Look;
use crate::pick;

/// The longest side of a picture on a screen of its own, in pixels. Someone can make it four
/// times as large as the screen shows it, and it still isn't larger than what iOS can draw.
pub const LARGE: u32 = 4096;
const NOT_A_PICTURE: &str = "This phone can’t show the picture. Save it to open it in another app.";

const NO_PORTRAIT: &str = "The photo library didn’t hand over this picture. Try again.";

/// An account, and a file or a load of it.
type Number = (u64, u64);

/// For the main thread, which hands it to the client or shows it.
pub enum Done {
    Picked(u64, u64, Picked),
    /// It may say where it was taken, so someone has to decide.
    Asks(u64, u64, Picked),
    Lost(u64, u64, Lost),
    Read(u64, Read, Option<Bytes>),
    Wrote(u64, u64),
    /// A film or a sound for iOS's player, or why there is none.
    Track(u64, u64, Result<Came, String>),
    /// Someone has to be asked before this one leaves the app, and whether its place can be
    /// taken out.
    Holds(u64, u64, bool),
    /// Something about a copy for Drive.
    Copied(u64, Copied),
    /// For the profile of this account, or why there is none.
    Portrait(u64, Result<Picture, String>),
    /// For a screen with one picture, if that is still there.
    Large(Weak<Look>, Result<Retained<UIImage>, String>),
    /// A file that someone wants to have, with its name.
    Ready(PathBuf, String),
    /// Why that didn't come.
    Unsaved(String),
}

/// What a file on its way into a message is.
struct About {
    mime: String,
    shape: Option<(u32, u32)>,
    small: Option<Vec<u8>>,
    /// That of the name, if Drive gets the very file that the library has.
    ending: Option<String>,
}

impl From<image::About> for About {
    fn from(about: image::About) -> Self {
        Self {
            mime: about.mime,
            shape: Some(about.shape),
            small: about.small,
            ending: None,
        }
    }
}

/// What another thread has found.
enum Found {
    Taken(Number, PathBuf, Result<About, Lost>),
    Drawn(Number, Option<Drawn>),
    Portrait(u64, Result<Picture, String>),
}

/// What a file is: its kind, its shape, and the size of its small picture.
type Known = (String, Option<(u32, u32)>, Option<u64>);

struct Pick {
    name: String,
    /// Only a photo has one, while the library gets it ready.
    progress: Option<Retained<NSProgress>>,
    /// What was last said of that, in hundredths.
    said: Option<u8>,
    /// Once it is in the app.
    about: Option<Known>,
}

/// A film or a document keeps its form. Where it was taken goes when `Helper` makes the copy
/// that stays.
fn take_as_it_is(from: &Path, into: &Path) -> Result<About, Lost> {
    // Both share their place on the disk, so even a long one takes no time.
    fs::copy(from, into).map_err(|why| match why.kind() {
        ErrorKind::StorageFull => Lost::Full,
        _ => Lost::Unreadable,
    })?;
    Ok(About {
        mime: kind_of(from),
        shape: None,
        small: None,
        ending: None,
    })
}

impl Pick {
    fn new(name: String) -> Self {
        Self {
            name,
            progress: None,
            said: None,
            about: None,
        }
    }
}

/// What a load is for.
pub enum Purpose {
    /// Among the messages, with no side longer than this.
    Small(u32),
    Large(Weak<Look>),
    /// Someone saves it, under this name.
    Save(String),
}

pub struct Files {
    helper: Helper,
    sender: Sender<Found>,
    found: Receiver<Found>,
    /// Asks the main thread to look for what is done.
    wake: fn(),
    /// For photos that are made into something else.
    folder: PathBuf,
    count: Cell<u64>,
    picks: RefCell<HashMap<Number, Pick>>,
    loads: RefCell<HashMap<Number, Purpose>>,
    small: RefCell<Pictures<Retained<UIImage>>>,
}

/// By the name's ending. The server looks at the bytes all the same.
fn kind_of(name: &Path) -> String {
    let ending = name.extension().and_then(|ending| ending.to_str());
    let kind = ending.and_then(|own| UTType::typeWithFilenameExtension(&NSString::from_str(own)));
    let mime = kind.and_then(|kind| kind.preferredMIMEType());
    mime.map_or_else(
        || "application/octet-stream".into(),
        |mime| mime.to_string(),
    )
}

/// The name of a photo or a film with the ending that fits what became of it.
fn with_ending(name: &str, mime: &str) -> String {
    let ending = match mime {
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "video/mp4" => "mp4",
        "video/x-m4v" => "m4v",
        mime if mime.starts_with("video/") => "mov",
        _ => "jpg",
    };
    format!("{name}.{ending}")
}

impl Files {
    /// `folder` is private to the app and left out of backups, and `stores` are those of the
    /// accounts.
    pub fn start(folder: &Path, stores: PathBuf, wake: fn()) -> Self {
        let has_store = move |owner: &str| SqliteBackend::holds(&stores, owner);
        let helper = Helper::start(
            folder.join("copies"),
            folder.join("loads"),
            has_store,
            move || {
                turn::wake(wake);
                true
            },
        )
        // As with the network's thread, a crash that iOS reports is better than an app that
        // loses files.
        .expect("the thread for files starts");
        let picks = folder.join("picks");
        // Only what an earlier run left.
        let _ = fs::remove_dir_all(&picks);
        let _ = fs::create_dir_all(&picks);
        let (sender, found) = channel();
        Self {
            helper,
            sender,
            found,
            wake,
            folder: picks,
            count: Cell::new(0),
            picks: RefCell::default(),
            loads: RefCell::default(),
            small: RefCell::default(),
        }
    }

    pub fn carry_out(&self, chore: Chore) {
        self.helper.carry_out(chore);
    }

    /// Does something in another thread, and wakes the main thread with what it found. Hundreds of
    /// files that somebody has picked don't get hundreds of threads, so say which one it is for.
    fn apart(
        &self,
        file: Option<u64>,
        otherwise: Found,
        find: impl FnOnce() -> Found + Send + 'static,
    ) {
        let (sender, wake) = (self.sender.clone(), self.wake);
        let work = move || {
            // The app never lets go of the other end.
            let _ = sender.send(find());
            turn::wake(wake);
        };
        let started = match file {
            Some(file) => self.helper.apart(file, work),
            None => {
                let thread = thread::Builder::new().name("pictures".into());
                thread.spawn(work).map(drop)
            }
        };
        if started.is_err() {
            let _ = self.sender.send(otherwise);
            turn::wake(self.wake);
        }
    }

    // Files on their way into a message.

    /// Gets a photo or a film out of the library, or out of iCloud first. What someone pastes or
    /// drops comes the same way, and can be any other file too.
    pub fn take_photo(&self, number: Number, name: String, photo: &NSItemProvider) {
        // What moves in a Live Photo isn't sent, so that one is a picture.
        let kind = pick::kind(photo);
        let into = self.fresh();
        let mut pick = Pick::new(name);
        let Some(kind) = kind else {
            self.picks.borrow_mut().insert(number, pick);
            let taken = Found::Taken(number, into, Err(Lost::Unreadable));
            let _ = self.sender.send(taken);
            turn::wake(self.wake);
            return;
        };
        let kind_name = kind.to_string();
        let is_picture = kind_name == pick::PICTURE;
        let is_seen = is_picture || kind_name == pick::FILM;
        let is_original = chores::is_original(number.1);
        let (sender, wake) = (self.sender.clone(), self.wake);
        let ready = RcBlock::new(move |url: *mut NSURL, _: *mut NSError| {
            // SAFETY: a valid URL or null, for the whole call. Its file is gone after that.
            let from = unsafe { url.as_ref() }.and_then(|url| url.to_file_path());
            let made = from.as_deref().filter(|_| is_picture);
            let made = made.and_then(|from| image::take_photo(from, &into, is_original));
            let about = match (made, from) {
                (Some(about), _) => Ok(About::from(about)),
                (None, None) => Err(Lost::Unreachable),
                (None, Some(_)) if is_picture && !is_original => Err(Lost::Unreadable),
                // A film, a document, or a photo for Drive of which there is no JPEG, such as one
                // that is too large for that.
                (None, Some(from)) => take_as_it_is(&from, &into).map(|about| {
                    // The name of anything else has its ending already.
                    let ending = from.extension().filter(|_| is_original && is_seen);
                    let ending = ending.map(|ending| ending.to_string_lossy().into_owned());
                    About { ending, ..about }
                }),
            };
            let _ = sender.send(Found::Taken(number, into.clone(), about));
            turn::wake(wake);
        });
        // SAFETY: the block has only what can go to another thread, and it is copied.
        let progress = unsafe {
            photo.loadFileRepresentationForTypeIdentifier_completionHandler(&kind, &ready)
        };
        pick.progress = Some(progress);
        self.picks.borrow_mut().insert(number, pick);
    }

    /// Gets a picture for a profile out of the library, or out of iCloud first.
    pub fn take_portrait(&self, account: u64, name: String, photo: &NSItemProvider) {
        let (sender, wake) = (self.sender.clone(), self.wake);
        let ready = RcBlock::new(move |url: *mut NSURL, _: *mut NSError| {
            // SAFETY: a valid URL or null, for the whole call. Its file is gone after that.
            let from = unsafe { url.as_ref() }.and_then(|url| url.to_file_path());
            let opened = from.and_then(|from| Some((fs::File::open(&from).ok()?, from)));
            let picture = match opened {
                Some((file, from)) => {
                    let source = Source::Stream(Box::new(file));
                    chores::portrait(&name, source, || image::portrait(&from))
                }
                None => Err(NO_PORTRAIT.to_owned()),
            };
            let _ = sender.send(Found::Portrait(account, picture));
            turn::wake(wake);
        });
        let kind = NSString::from_str(pick::PICTURE);
        // SAFETY: the block has only what can go to another thread, and it is copied.
        let _progress = unsafe {
            photo.loadFileRepresentationForTypeIdentifier_completionHandler(&kind, &ready)
        };
    }

    /// A place for a file that is made here.
    fn fresh(&self) -> PathBuf {
        self.count.set(self.count.get() + 1);
        self.folder.join(self.count.get().to_string())
    }

    /// Takes what the camera has just seen.
    pub fn take_shot(&self, number: Number, name: String, shot: Retained<UIImage>) {
        self.picks.borrow_mut().insert(number, Pick::new(name));
        let into = self.fresh();
        let otherwise = Found::Taken(number, into.clone(), Err(Lost::Unreadable));
        self.apart(Some(number.1), otherwise, move || {
            let about = image::take_shot(&shot, &into).ok_or(Lost::Unreadable);
            Found::Taken(number, into, about.map(About::from))
        });
    }

    /// Takes a document that iOS has copied into the app's temporary folder.
    pub fn take_document(&self, number: Number, name: String, path: PathBuf) {
        let mime = kind_of(&path);
        self.picks.borrow_mut().insert(number, Pick::new(name));
        let from = path.clone();
        let otherwise = Found::Taken(number, path, Err(Lost::Unreadable));
        self.apart(Some(number.1), otherwise, move || {
            let is_picture = mime.starts_with("image/");
            let seen = is_picture.then(|| image::inspect(&from)).flatten();
            let (shape, small) = seen.map_or((None, None), |(shape, small)| (Some(shape), small));
            let about = About {
                mime,
                shape,
                small,
                ending: None,
            };
            Found::Taken(number, from, Ok(about))
        });
    }

    /// Nobody wants this file any more.
    pub fn drop_pick(&self, number: Number) {
        let pick = self.picks.borrow_mut().remove(&number);
        if let Some(progress) = pick.and_then(|pick| pick.progress) {
            progress.cancel();
        }
    }

    /// How far photos are of which that has changed, and whether any is still on its way.
    pub fn progress(&self) -> (Vec<(Number, Fetched)>, bool) {
        let mut picks = self.picks.borrow_mut();
        let mut news = Vec::new();
        let mut waits = false;
        for (number, pick) in picks.iter_mut() {
            let Some(progress) = &pick.progress else {
                continue;
            };
            waits = true;
            let done = (progress.fractionCompleted() * 100.).clamp(0., 99.) as u8;
            // A photo that is on the phone is there at once, and needs no number.
            if done > 0 && pick.said.replace(done) != Some(done) {
                let done = Some(done);
                news.push((*number, Fetched { size: None, done }));
            }
        }
        (news, waits)
    }

    /// It lies in the app. Now it is copied to where it can stay until the server has it.
    fn copy(
        &self,
        number: Number,
        path: PathBuf,
        about: Result<About, Lost>,
        client: &Client,
        random: fn() -> Option<[u8; 16]>,
    ) -> Option<Done> {
        // The account can be gone meanwhile.
        let owner = client.owner(number.0).map(str::to_owned);
        let all = owner.zip(random()).ok_or(Lost::Unreadable);
        let mut picks = self.picks.borrow_mut();
        let (about, (owner, random)) = match about.and_then(|about| Ok((about, all?))) {
            Ok(all) if picks.contains_key(&number) => all,
            found => {
                let _ = fs::remove_file(path);
                // If someone has taken it out, there is nothing to say.
                picks.remove(&number)?;
                let lost = found.err()?;
                return Some(Done::Lost(number.0, number.1, lost));
            }
        };
        let About {
            mime,
            shape,
            small,
            ending,
        } = about;
        let pick = picks.get_mut(&number)?;
        pick.progress = None;
        if let Some(ending) = ending {
            pick.name = format!("{}.{ending}", pick.name);
        }
        let size = small.as_ref().map(|small| small.len() as u64);
        pick.about = Some((mime, shape, size));
        let source = match small {
            Some(small) => Source::Picture(path, small),
            None => Source::File(path),
        };
        let most = client.largest(number.0);
        self.helper.take(number, owner, source, most, random);
        None
    }

    fn picked(&self, number: Number, copy: Result<Kept, Lost>) -> Option<Done> {
        let pick = self.picks.borrow_mut().remove(&number);
        let Kept { source, size, asks } = match copy {
            Ok(copy) => copy,
            Err(lost) => return Some(Done::Lost(number.0, number.1, lost)),
        };
        // If someone took it out meanwhile, the client says that the copy can go.
        let (name, about) = pick.map_or((String::new(), None), |pick| (pick.name, pick.about));
        let (mime, shape, thumbnail_size) =
            about.unwrap_or_else(|| ("application/octet-stream".into(), None, None));
        let is_seen = mime.starts_with("image/") || mime.starts_with("video/");
        let is_photo = Path::new(&name).extension().is_none() && is_seen;
        let picked = Picked {
            source,
            name: if is_photo {
                with_ending(&name, &mime)
            } else {
                name
            },
            mime,
            size,
            modified: None,
            dimensions: shape.map(|(wide, high)| format!("{wide}x{high}")),
            thumbnail_size,
        };
        let done = if asks { Done::Asks } else { Done::Picked };
        Some(done(number.0, number.1, picked))
    }

    // Files of messages.

    /// Something is being loaded for this. Say so before the chores that the load itself
    /// brings.
    pub fn collect(&self, number: Number, owner: String, purpose: Purpose) {
        let goal = match purpose {
            Purpose::Small(_) => Goal::Memory,
            Purpose::Large(_) => Goal::File,
            Purpose::Save(_) => Goal::Hand,
        };
        self.loads.borrow_mut().insert(number, purpose);
        self.helper.collect(number, owner, goal);
    }

    /// Nobody waits for it any more.
    pub fn drop_load(&self, number: Number) {
        self.loads.borrow_mut().remove(&number);
        self.helper.drop_load(number.0, number.1);
    }

    /// Someone is done with a file that was ready.
    pub fn forget(&self, path: PathBuf) {
        self.helper.forget(path);
    }

    /// The pictures among the messages.
    pub fn small(&self) -> &RefCell<Pictures<Retained<UIImage>>> {
        &self.small
    }

    fn loaded(&self, number: Number, what: Result<Loaded, String>) -> Option<Done> {
        let mut loads = self.loads.borrow_mut();
        let what = match (loads.get(&number)?, what) {
            (Purpose::Small(side), Ok(Loaded::Memory(bytes))) => {
                let side = *side;
                self.apart(None, Found::Drawn(number, None), move || {
                    Found::Drawn(number, image::of_bytes(&bytes, side))
                });
                return None;
            }
            (Purpose::Large(_), Ok(Loaded::File(path))) => {
                self.apart(None, Found::Drawn(number, None), move || {
                    let drawn = image::of_file(&path, LARGE);
                    let _ = fs::remove_file(path);
                    Found::Drawn(number, drawn)
                });
                return None;
            }
            (_, what) => what,
        };
        match (loads.remove(&number)?, what) {
            (Purpose::Save(name), Ok(Loaded::File(path))) => Some(Done::Ready(path, name)),
            (Purpose::Save(_), Err(why)) => Some(Done::Unsaved(why)),
            (Purpose::Large(look), Err(why)) => Some(Done::Large(look, Err(why))),
            (Purpose::Small(_), _) => {
                self.small.borrow_mut().done(number.0, number.1, None);
                None
            }
            // Each comes to where it was asked for.
            (_, Ok(_)) => None,
        }
    }

    fn drawn(&self, number: Number, drawn: Option<Drawn>) -> Option<Done> {
        match self.loads.borrow_mut().remove(&number)? {
            Purpose::Small(_) => {
                self.small.borrow_mut().done(number.0, number.1, drawn);
                None
            }
            Purpose::Large(look) => {
                let drawn = drawn.map(|(image, _)| image);
                Some(Done::Large(look, drawn.ok_or(NOT_A_PICTURE.into())))
            }
            Purpose::Save(_) => None,
        }
    }

    /// What has happened since the last call. `random` names copies.
    pub fn events(&self, client: &Client, random: fn() -> Option<[u8; 16]>) -> Vec<Done> {
        let mut all = Vec::new();
        for found in self.found.try_iter() {
            all.extend(match found {
                Found::Taken(number, path, about) => self.copy(number, path, about, client, random),
                Found::Drawn(number, drawn) => self.drawn(number, drawn),
                Found::Portrait(account, picture) => Some(Done::Portrait(account, picture)),
            });
        }
        for done in self.helper.events() {
            all.extend(match done {
                Helped::Read {
                    account,
                    read,
                    bytes,
                } => Some(Done::Read(account, read, bytes)),
                Helped::Taken {
                    account,
                    file,
                    copy,
                } => self.picked((account, file), copy),
                Helped::Wrote { account, load } => Some(Done::Wrote(account, load)),
                Helped::Track {
                    account,
                    load,
                    what,
                } => Some(Done::Track(account, load, what)),
                Helped::Holds {
                    account,
                    load,
                    can_clean,
                } => Some(Done::Holds(account, load, can_clean)),
                Helped::Copied { account, what } => Some(Done::Copied(account, what)),
                Helped::Loaded {
                    account,
                    load,
                    what,
                } => self.loaded((account, load), what),
            });
        }
        all
    }

    /// A picture among the messages, if it is there. Otherwise it is wanted from now on.
    pub fn picture(&self, key: &Key) -> Option<Retained<UIImage>> {
        let found = self.small.borrow_mut().get(key);
        found.map(|image| (*image).clone())
    }
}
