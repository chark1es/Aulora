//! What files in messages need from Android itself: opening what another app hands over, and
//! writing into Downloads. `Helper` of `aulora-screens` does everything else away from the
//! main thread.
//!
//! Android lets the app read a picked file only for a while, so it is copied first. The
//! copies lie beside the accounts' stores, are private to the app and left out of backups,
//! and go when someone signs out.

use std::{
    cell::RefCell,
    collections::HashMap,
    fs::{self, File},
    io::{self, Read as _},
    os::fd::FromRawFd as _,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{Receiver, Sender, channel},
    },
    thread,
};

use aulora_account::Bytes;
use aulora_screens::{
    chores::{Done as Helped, Goal, Helper, Loaded, Source},
    files::{Chore, Fetched, Lost, Picked, Read},
};
use aulora_storage::SqliteBackend;
use jni::{
    Env,
    errors::{Error, Result},
    objects::{JObjectArray, JString},
    refs::{Global, Reference as _},
    sys::jint,
};

use crate::{
    android::*,
    net::{waker, with_env},
};

/// How often somebody hears how far a copy is, in bytes.
const OFTEN: u64 = 4 << 20;
const DOWNLOADS: &str = "content://media/external/downloads";
const UNSAVED: &str = "Couldn’t save the file. This phone may have no room for it.";

/// A file that someone picked, and for whom.
pub struct Chosen {
    pub account: u64,
    /// The number that the client gave it.
    pub file: u64,
    pub owner: String,
    pub from: Global<Uri<'static>>,
    /// The largest size that the server takes, as far as it is known.
    pub most: Option<u64>,
    /// Names the copy.
    pub random: [u8; 16],
}

/// A file that someone saves in Android's own Downloads.
pub struct Saving {
    pub account: u64,
    pub load: u64,
    pub owner: String,
    pub name: String,
    pub mime: Option<String>,
}

/// For the main thread, which hands it to the client.
pub enum Done {
    Fetching(u64, u64, Fetched),
    Picked(u64, u64, Picked),
    Lost(u64, u64, Lost),
    Read(u64, Read, Option<Bytes>),
    Wrote(u64, u64),
    Saved,
    /// Whose file it was, its load, and why it isn't there.
    Unsaved(u64, u64, String),
    /// A picture with its size in bytes, if it can be shown. By account and load.
    Shown(u64, u64, Option<Picture>),
}

pub type Picture = (Global<Bitmap<'static>>, usize);

/// What the threads for files need.
struct Desk {
    resolver: Global<ContentResolver<'static>>,
    /// Of this app. Its own files never go into a message by way of another app.
    package: String,
    done: Sender<Done>,
    wake: Box<dyn Fn() -> bool + Send + Sync>,
}

impl Desk {
    fn tell(&self, done: Done) {
        if self.done.send(done).is_ok() {
            (self.wake)();
        }
    }
}

pub struct Files {
    desk: Arc<Desk>,
    done: Receiver<Done>,
    /// Without a folder nothing is added or saved.
    helper: Option<Helper>,
    /// What other apps say about the files that are being copied, by account and file.
    picks: RefCell<HashMap<(u64, u64), Told>>,
    /// By account and load.
    saves: RefCell<HashMap<(u64, u64), Saving>>,
    /// The longest side that each picture needs, by the same.
    shows: RefCell<HashMap<(u64, u64), jint>>,
}

impl Files {
    /// `folder` is private to the app and left out of backups. `stores` in it are those of
    /// the accounts.
    pub fn start(env: &mut Env, context: &Context, folder: Option<&Path>) -> Result<Self> {
        // The activity that starts the app must not stay in memory for this.
        let context = context.get_application_context(env)?;
        let resolver = context.get_content_resolver(env)?;
        let (sender, done) = channel();
        let desk = Arc::new(Desk {
            resolver: env.new_global_ref(&resolver)?,
            package: context.get_package_name(env)?.try_to_string(env)?,
            done: sender,
            wake: Box::new(waker(env)?),
        });
        let helper = match folder {
            Some(folder) => {
                let stores = folder.join("stores");
                let has_store = move |owner: &str| SqliteBackend::holds(&stores, owner);
                let wake = waker(env)?;
                let started =
                    Helper::start(folder.join("files"), folder.join("loads"), has_store, wake);
                Some(started.map_err(|_| Error::NullPtr("files thread"))?)
            }
            None => None,
        };
        Ok(Self {
            desk,
            done,
            helper,
            picks: RefCell::default(),
            saves: RefCell::default(),
            shows: RefCell::default(),
        })
    }

    pub fn carry_out(&self, chore: Chore) {
        if let Some(helper) = &self.helper {
            helper.carry_out(chore);
        }
    }

    pub fn events(&self) -> Vec<Done> {
        let mut all: Vec<Done> = self.done.try_iter().collect();
        let helped = self.helper.iter().flat_map(Helper::events);
        all.extend(helped.filter_map(|done| self.translate(done)));
        all
    }

    fn translate(&self, done: Helped) -> Option<Done> {
        Some(match done {
            Helped::Read {
                account,
                read,
                bytes,
            } => Done::Read(account, read, bytes),
            Helped::Taken {
                account,
                file,
                copy,
            } => {
                let told = self.picks.borrow_mut().remove(&(account, file));
                let about = told.and_then(|told| take(&told)).unwrap_or_default();
                match copy {
                    Ok((source, size)) => Done::Picked(account, file, about.picked(source, size)),
                    Err(lost) => Done::Lost(account, file, lost),
                }
            }
            Helped::Wrote { account, load } => Done::Wrote(account, load),
            Helped::Loaded {
                account,
                load,
                what,
            } => {
                let side = self.shows.borrow_mut().remove(&(account, load));
                if let Some(side) = side {
                    let Ok(Loaded::Memory(bytes)) = what else {
                        return Some(Done::Shown(account, load, None));
                    };
                    self.read_picture((account, load), bytes, side);
                    return None;
                }
                let saving = self.saves.borrow_mut().remove(&(account, load));
                match (what, saving) {
                    (Ok(Loaded::File(path)), Some(saving)) => {
                        self.publish(saving, path);
                        return None;
                    }
                    (Err(why), _) => Done::Unsaved(account, load, why),
                    (Ok(_), _) => return None,
                }
            }
        })
    }

    /// Call it before the chores that the load itself brings.
    pub fn save(&self, saving: Saving) {
        let key = (saving.account, saving.load);
        let Some(helper) = &self.helper else {
            self.desk
                .tell(Done::Unsaved(key.0, key.1, UNSAVED.to_owned()));
            return;
        };
        helper.collect(key, saving.owner.clone(), Goal::File);
        self.saves.borrow_mut().insert(key, saving);
    }

    /// The same for a picture that is only shown.
    pub fn show(&self, key: (u64, u64), owner: String, side: jint) {
        let Some(helper) = &self.helper else {
            self.desk.tell(Done::Shown(key.0, key.1, None));
            return;
        };
        helper.collect(key, owner, Goal::Memory);
        self.shows.borrow_mut().insert(key, side);
    }

    fn read_picture(&self, (account, load): (u64, u64), bytes: Vec<u8>, side: jint) {
        let desk = self.desk.clone();
        let begun = thread::Builder::new()
            .name("picture".into())
            .spawn(move || {
                // Whatever isn't a picture after all is only an exception in Java.
                let picture = with_env(|env| picture(env, &bytes, side)).ok();
                desk.tell(Done::Shown(account, load, picture));
            });
        if begun.is_err() {
            self.desk.tell(Done::Shown(account, load, None));
        }
    }

    /// Puts a file that has arrived where someone finds it.
    fn publish(&self, saving: Saving, path: PathBuf) {
        let desk = self.desk.clone();
        let (account, load, from) = (saving.account, saving.load, path.clone());
        let begun = thread::Builder::new().name("save".into()).spawn(move || {
            let saved = desk.save(&saving, &path);
            // It was only there for a moment.
            let _ = fs::remove_file(&path);
            desk.tell(if saved {
                Done::Saved
            } else {
                Done::Unsaved(account, load, UNSAVED.to_owned())
            });
        });
        if let (Err(_), Some(helper)) = (begun, &self.helper) {
            helper.forget(from);
            self.desk
                .tell(Done::Unsaved(account, load, UNSAVED.to_owned()));
        }
    }

    pub fn take(&self, chosen: Chosen) {
        let key = (chosen.account, chosen.file);
        let Some(helper) = &self.helper else {
            self.desk.tell(Done::Lost(key.0, key.1, Lost::Unreadable));
            return;
        };
        let told = Told::default();
        self.picks.borrow_mut().insert(key, told.clone());
        let foreign = Foreign {
            desk: self.desk.clone(),
            key,
            from: chosen.from,
            told,
            opened: None,
            size: None,
            had: 0,
            said: 0,
        };
        let source = Source::Stream(Box::new(foreign));
        helper.take(key, chosen.owner, source, chosen.most, chosen.random);
    }
}

/// What another app says about a file.
#[derive(Default)]
struct About {
    name: Option<String>,
    size: Option<u64>,
    mime: Option<String>,
}

impl About {
    fn picked(self, source: String, size: u64) -> Picked {
        Picked {
            source,
            name: self.name.unwrap_or_else(|| "File".into()),
            mime: self
                .mime
                .unwrap_or_else(|| "application/octet-stream".into()),
            size,
            modified: None,
            dimensions: None,
            thumbnail_size: None,
        }
    }
}

/// Filled in by the thread that copies the file.
type Told = Arc<Mutex<Option<About>>>;

fn take(told: &Told) -> Option<About> {
    told.lock().unwrap_or_else(PoisonError::into_inner).take()
}

impl Desk {
    /// Whoever has the file can take its time, so this never happens on the main thread.
    fn open(&self, from: &Uri) -> Option<(About, File)> {
        let opened = with_env(|env| {
            if !self.is_foreign(env, from)? {
                return Ok(None);
            }
            let about = self.about(env, from)?;
            let file = open(env, &self.resolver, from, "r")?;
            Ok(file.map(|file| (about, file)))
        });
        opened.ok().flatten()
    }

    /// Any app can name any address. One of this app itself, or a plain path into its
    /// folders, would send away what only this app can read.
    fn is_foreign(&self, env: &mut Env, from: &Uri) -> Result<bool> {
        let scheme = from.get_scheme(env)?;
        let authority = from.get_authority(env)?;
        if scheme.is_null() || authority.is_null() {
            return Ok(false);
        }
        let scheme = scheme.try_to_string(env)?;
        let authority = authority.try_to_string(env)?;
        // It can begin with the number of a user of the phone.
        let authority = authority.rsplit('@').next().unwrap_or_default();
        Ok(scheme == "content" && !authority.starts_with(&self.package))
    }

    fn about(&self, env: &mut Env, from: &Uri) -> Result<About> {
        // Values of `OpenableColumns`.
        const COLUMNS: [&str; 2] = ["_display_name", "_size"];
        let mime = self.resolver.get_type(env, from)?;
        let mime = if mime.is_null() {
            None
        } else {
            Some(mime.try_to_string(env)?)
        };
        let mut about = About {
            name: None,
            size: None,
            mime,
        };
        let columns = JObjectArray::<JString>::new(env, COLUMNS.len(), JString::null())?;
        for (at, column) in COLUMNS.into_iter().enumerate() {
            let column = env.new_string(column)?;
            columns.set_element(env, at, &column)?;
        }
        let (all, order) = (JString::null(), JString::null());
        let values = JObjectArray::<JString>::null();
        let found = self
            .resolver
            .query(env, from, &columns, &all, &values, &order)?;
        if found.is_null() {
            return Ok(about);
        }
        if found.move_to_first(env)? {
            // A provider can leave a column out, or not know what to put into it.
            for (at, column) in COLUMNS.into_iter().enumerate() {
                let column = env.new_string(column)?;
                let place = found.get_column_index(env, &column)?;
                if place < 0 || found.is_null_at(env, place)? {
                    continue;
                }
                if at == 0 {
                    about.name = Some(found.get_string(env, place)?.try_to_string(env)?);
                } else {
                    about.size = u64::try_from(found.get_long(env, place)?).ok();
                }
            }
        }
        found.close(env)?;
        Ok(about)
    }
}

/// Android's own reader of pictures, in the size in which this one is shown. The listener says
/// that before anything is in memory.
fn picture(env: &mut Env, bytes: &[u8], side: jint) -> Result<Picture> {
    let bytes = env.byte_array_from_slice(bytes)?;
    let bytes = ByteBuffer::wrap(env, &bytes)?;
    let source = ImageDecoder::create_source(env, &bytes)?;
    let listener = PictureListener::new(env, side.into(), 0)?;
    let picture = ImageDecoder::decode_bitmap(env, &source, &listener)?;
    let size = picture.get_allocation_byte_count(env)?;
    let size = usize::try_from(size).unwrap_or_default();
    Ok((env.new_global_ref(&picture)?, size))
}

/// `mode` is `r` or `w`. Nothing if whoever has the file gives none.
fn open(env: &mut Env, resolver: &ContentResolver, at: &Uri, mode: &str) -> Result<Option<File>> {
    let mode = env.new_string(mode)?;
    let opened = resolver.open_file_descriptor(env, at, &mode)?;
    if opened.is_null() {
        return Ok(None);
    }
    let descriptor: jint = opened.detach_fd(env)?;
    if descriptor < 0 {
        return Ok(None);
    }
    // SAFETY: `detachFd` gives an open descriptor away for good. Nothing else closes it.
    Ok(Some(unsafe { File::from_raw_fd(descriptor) }))
}

/// What another app hands over. It is opened by whoever begins to read it.
struct Foreign {
    desk: Arc<Desk>,
    /// Account and file.
    key: (u64, u64),
    from: Global<Uri<'static>>,
    told: Told,
    opened: Option<File>,
    size: Option<u64>,
    had: u64,
    said: u64,
}

impl io::Read for Foreign {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if self.opened.is_none() {
            let found = self.desk.open(&self.from);
            let (about, file) = found.ok_or(io::ErrorKind::PermissionDenied)?;
            self.size = about.size.filter(|size| *size > 0);
            let mut told = self.told.lock().unwrap_or_else(PoisonError::into_inner);
            *told = Some(about);
            self.opened = Some(file);
        }
        let Some(from) = &mut self.opened else {
            return Ok(0);
        };
        let count = from.read(into)?;
        self.had += count as u64;
        // Now and then somebody hears how far it is.
        if self.had - self.said >= OFTEN {
            self.said = self.had;
            let size = self.size;
            let done = size.map(|size| (self.had.saturating_mul(100) / size).min(99) as u8);
            let fetched = Fetched { size, done };
            self.desk
                .tell(Done::Fetching(self.key.0, self.key.1, fetched));
        }
        Ok(count)
    }
}

/// Android's own Downloads. An app needs no permission for what it puts there itself.
impl Desk {
    fn save(&self, saving: &Saving, path: &Path) -> bool {
        let Ok(Some((mut to, at))) = with_env(|env| self.create(env, saving)) else {
            return false;
        };
        let written = File::open(path).and_then(|mut from| io::copy(&mut from, &mut to));
        drop(to);
        let saved = written.is_ok() && with_env(|env| self.publish(env, &at)).is_ok();
        if !saved {
            // Half a file is worse than none. If this fails, Android does it in a week.
            let _ = with_env(|env| self.delete(env, &at));
        }
        saved
    }

    /// A file that other apps don't see yet.
    fn create(
        &self,
        env: &mut Env,
        saving: &Saving,
    ) -> Result<Option<(File, Global<Uri<'static>>)>> {
        let values = ContentValues::new(env)?;
        put(env, &values, "_display_name", &saving.name)?;
        if let Some(mime) = &saving.mime {
            put(env, &values, "mime_type", mime)?;
        }
        put(env, &values, "is_pending", "1")?;
        let downloads = env.new_string(DOWNLOADS)?;
        let downloads = Uri::parse(env, &downloads)?;
        let at = self.resolver.insert(env, &downloads, &values)?;
        if at.is_null() {
            return Ok(None);
        }
        let to = open(env, &self.resolver, &at, "w")?;
        let at = env.new_global_ref(&at)?;
        Ok(to.map(|to| (to, at)))
    }

    /// From now on it is there for everyone.
    fn publish(&self, env: &mut Env, at: &Uri) -> Result<()> {
        let values = ContentValues::new(env)?;
        put(env, &values, "is_pending", "0")?;
        let (which, those) = (JString::null(), JObjectArray::<JString>::null());
        self.resolver.update(env, at, &values, &which, &those)?;
        Ok(())
    }

    fn delete(&self, env: &mut Env, at: &Uri) -> Result<()> {
        let (which, those) = (JString::null(), JObjectArray::<JString>::null());
        self.resolver.delete(env, at, &which, &those)?;
        Ok(())
    }
}

fn put(env: &mut Env, values: &ContentValues, name: &str, value: &str) -> Result<()> {
    let name = env.new_string(name)?;
    let value = env.new_string(value)?;
    values.put(env, &name, &value)
}
