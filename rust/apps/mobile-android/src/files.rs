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
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{Receiver, Sender, channel},
    },
    thread,
};

use aulora_account::Bytes;
use aulora_api::attachments::MAX_THUMBNAIL;
use aulora_screens::{
    chores::{self, Done as Helped, Goal, Helper, Loaded, Picture as Portrait, Source},
    drive::Copied,
    files::{Chore, Fetched, File as Shown, Lost, Picked, Read},
    pictures::{Reading, What, shrink},
    playing::Came,
    standing,
};
use aulora_storage::SqliteBackend;
use jni::{
    Env,
    errors::{Error, Result},
    objects::{JObject, JObjectArray, JString},
    refs::{Global, Reference as _},
    sys::jint,
};

use crate::{
    android::*,
    callbacks::pictures::{code, measured},
    model::picks::Picks,
    net::{NEWS, waker, with_env},
};

/// How often somebody hears how far a copy is, in bytes.
const OFTEN: u64 = 4 << 20;
/// The longest side of a picture that someone opens.
pub const LARGE: jint = 2048;
/// Pictures are read one at a time, because several large ones are more than Android lets an app
/// have. The main thread never waits for it.
static TURN: Mutex<()> = Mutex::new(());
const DOWNLOADS: &str = "content://media/external/downloads";
const UNSAVED: &str = "Couldn’t save the file. This phone may have no room for it.";

/// Who has a file that someone picked.
pub enum Held {
    /// Another app has it.
    App(Global<Uri<'static>>),
    /// The same, but this app may read it only as long as `_leave` is there: a picture of a
    /// keyboard, or something that somebody dropped.
    Lent {
        address: Global<Uri<'static>>,
        _leave: Global<JObject<'static>>,
    },
    /// The camera app has just written it for this one.
    Camera(Shot),
}

/// A place for a photo of the camera app, which can say where it was taken. Whatever is there goes
/// with this, also if nobody takes it after all.
pub struct Shot(PathBuf);

impl Shot {
    pub fn new(path: PathBuf) -> Self {
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    /// Whether the camera app has written one.
    pub fn is_there(&self) -> bool {
        self.0.metadata().is_ok_and(|file| file.len() > 0)
    }
}

impl Drop for Shot {
    fn drop(&mut self) {
        // It isn't there either if nobody opened the camera, or once it was read.
        let _ = fs::remove_file(&self.0);
    }
}

/// A file that someone picked, and for whom.
pub struct Chosen {
    pub account: u64,
    /// The number that the client gave it.
    pub file: u64,
    pub owner: String,
    pub from: Held,
    /// The largest size that the server takes, as far as it is known.
    pub most: Option<u64>,
    /// Names the copy.
    pub random: [u8; 16],
}

/// A file that someone saves in Android's own Downloads.
pub struct Saving {
    pub account: u64,
    pub load: u64,
    pub what: What,
    pub owner: String,
    pub name: String,
    pub mime: Option<String>,
}

/// A file that is in Downloads now.
pub struct Saved {
    pub account: u64,
    pub what: What,
    /// By which other apps find it.
    pub at: Global<Uri<'static>>,
    pub mime: Option<String>,
}

/// For the main thread, which hands it to the client.
pub enum Done {
    Fetching(u64, u64, Fetched),
    Picked(u64, u64, Picked),
    /// It may say where it was taken, so someone has to decide.
    Asks(u64, u64, Picked),
    Lost(u64, u64, Lost),
    Read(u64, Read, Option<Bytes>),
    Wrote(u64, u64),
    /// A film or a sound for Android's player, or why there is none.
    Track(u64, u64, std::result::Result<Came, String>),
    /// Someone has to be asked before this one leaves the app, and whether its place can be
    /// taken out.
    Holds(u64, u64, bool),
    /// Something about a copy for Drive.
    Copied(u64, Copied),
    /// For the profile of this account, or why there is none.
    Portrait(u64, std::result::Result<Portrait, String>),
    Saved(Saved),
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
    /// For pictures that this app has made, until they are copied.
    drafts: Option<PathBuf>,
    done: Sender<Done>,
    /// What another app says about a file that is copied next.
    abouts: Sender<((u64, u64), About)>,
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
    abouts: Receiver<((u64, u64), About)>,
    /// Without a folder nothing is added or saved.
    helper: Option<Helper>,
    /// What other apps say about the files that are being copied, by account and file.
    picks: RefCell<Picks<About>>,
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
        let (says, abouts) = channel();
        let drafts = folder.map(|folder| folder.join("drafts"));
        if let Some(drafts) = &drafts {
            // What an earlier run was making. There are only ever a few.
            let _ = fs::remove_dir_all(drafts);
        }
        let desk = Arc::new(Desk {
            resolver: env.new_global_ref(&resolver)?,
            package: context.get_package_name(env)?.try_to_string(env)?,
            drafts,
            done: sender,
            abouts: says,
            wake: Box::new(waker(env, NEWS)?),
        });
        let helper = match folder {
            Some(folder) => {
                let stores = folder.join("stores");
                let has_store = move |owner: &str| SqliteBackend::holds(&stores, owner);
                let wake = waker(env, NEWS)?;
                let started =
                    Helper::start(folder.join("files"), folder.join("loads"), has_store, wake);
                Some(started.map_err(|_| Error::NullPtr("files thread"))?)
            }
            None => None,
        };
        Ok(Self {
            desk,
            done,
            abouts,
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
        // These first: what another app says about a file is sent before its copy is.
        let helped: Vec<Helped> = self.helper.iter().flat_map(Helper::events).collect();
        for (key, about) in self.abouts.try_iter() {
            self.picks.borrow_mut().says(key, about);
        }
        let mut all: Vec<Done> = self.done.try_iter().collect();
        let helped = helped.into_iter();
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
                let about = self.picks.borrow_mut().ends((account, file));
                let about = about.unwrap_or_default();
                match copy {
                    Ok(kept) => {
                        let done = if kept.asks { Done::Asks } else { Done::Picked };
                        done(account, file, about.picked(kept.source, kept.size))
                    }
                    Err(lost) => Done::Lost(account, file, lost),
                }
            }
            Helped::Wrote { account, load } => Done::Wrote(account, load),
            Helped::Track {
                account,
                load,
                what,
            } => Done::Track(account, load, what),
            Helped::Holds {
                account,
                load,
                can_clean,
            } => Done::Holds(account, load, can_clean),
            Helped::Copied { account, what } => Done::Copied(account, what),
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
        helper.collect(key, saving.owner.clone(), Goal::Hand);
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
            desk.tell(match saved {
                Some(at) => Done::Saved(Saved {
                    account,
                    what: saving.what,
                    at,
                    mime: saving.mime,
                }),
                None => Done::Unsaved(account, load, UNSAVED.to_owned()),
            });
        });
        if let (Err(_), Some(helper)) = (begun, &self.helper) {
            helper.forget(from);
            self.desk
                .tell(Done::Unsaved(account, load, UNSAVED.to_owned()));
        }
    }

    /// Opens a file and copies it, away from the main thread, because another app can take its time
    /// for that.
    pub fn take(&self, chosen: Chosen) {
        let key = (chosen.account, chosen.file);
        let desk = self.desk.clone();
        let Some(helper) = &self.helper else {
            desk.tell(Done::Lost(key.0, key.1, Lost::Unreadable));
            return;
        };
        // They can sign out before the other app is done.
        let whose = helper.whose(key.1, chosen.owner.clone());
        let (most, random) = (chosen.most, chosen.random);
        self.picks.borrow_mut().begins(key);
        helper.take_for(
            key,
            whose,
            move || {
                let (about, source) = desk.prepare(&chosen)?;
                // It has to be there before the copy is.
                let _ = desk.abouts.send((key, about));
                Ok(source)
            },
            most,
            random,
        );
    }

    /// Makes a picture for a profile of a file that another app has.
    pub fn take_portrait(&self, account: u64, from: Global<Uri<'static>>) {
        let desk = self.desk.clone();
        let begun = thread::Builder::new()
            .name("portrait".into())
            .spawn(move || {
                let picture = desk.portrait(&from);
                desk.tell(Done::Portrait(account, picture));
            });
        if begun.is_err() {
            let none = Err(NO_PORTRAIT.to_owned());
            self.desk.tell(Done::Portrait(account, none));
        }
    }
}

/// What another app says about a file.
#[derive(Default)]
struct About {
    name: Option<String>,
    size: Option<u64>,
    mime: Option<String>,
    /// Of a picture, such as `1280x720`.
    dimensions: Option<String>,
    thumbnail_size: Option<u64>,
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
            dimensions: self.dimensions,
            thumbnail_size: self.thumbnail_size,
        }
    }
}

const NO_PORTRAIT: &str = "This picture can’t be read. Choose another one.";
/// The longest side of a picture for a profile that is drawn again. Nobody sees it larger.
const PORTRAIT: jint = 1024;
/// A picture that is larger than this goes as it is, without a small one.
const LARGEST_PICTURE: u64 = 32 << 20;
/// The longest side of a small picture, in pixels.
const SMALL: jint = 640;
/// A picture that is this small needs no smaller one.
const LIGHT: usize = 256 << 10;
/// The longest side of a photo that becomes a JPEG. More than any screen has.
const JPEG: jint = 4096;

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

    fn portrait(&self, from: &Uri) -> std::result::Result<Portrait, String> {
        let read = self.open(from).and_then(|(about, file)| {
            let mut bytes = Vec::new();
            file.take(LARGEST_PICTURE).read_to_end(&mut bytes).ok()?;
            Some((about.name.unwrap_or_else(|| "Picture".into()), bytes))
        });
        let (name, bytes) = read.ok_or_else(|| NO_PORTRAIT.to_owned())?;
        let source = Source::Stream(Box::new(io::Cursor::new(bytes.clone())));
        chores::portrait(&name, source, || {
            with_env(|env| {
                let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
                let picture = decode(env, &bytes, PORTRAIT, Reading::Own)?;
                let format = CompressFormat::jpeg(env)?;
                compress(env, &picture, &format, 85)
            })
            .ok()
        })
    }

    /// Opens a file. A picture for a message is read at once, for a small one that others see
    /// first. Drive gets what was picked.
    fn prepare(self: &Arc<Self>, chosen: &Chosen) -> std::result::Result<(About, Source), Lost> {
        let opened = match &chosen.from {
            Held::App(from) | Held::Lent { address: from, .. } => self.open(from),
            Held::Camera(shot) => taken(shot.path()),
        };
        let (mut about, file) = opened.ok_or(Lost::Unreadable)?;
        let mime = about.mime.clone().unwrap_or_default();
        // Some keyboards don't say how large their pictures are. Then it shows while reading.
        let is_small = about.size.is_none_or(|size| size < LARGEST_PICTURE);
        let mut from = Foreign {
            desk: self.clone(),
            key: (chosen.account, chosen.file),
            opened: file,
            size: about.size.filter(|size| *size > 0),
            had: 0,
            said: 0,
        };
        if chores::is_original(chosen.file) {
            return Ok((about, Source::Stream(Box::new(from))));
        }
        let Some(drafts) = self
            .drafts
            .as_ref()
            .filter(|_| is_small && mime.starts_with("image/"))
        else {
            return Ok((about, Source::Stream(Box::new(from))));
        };
        let name: String = chosen.random.iter().map(|b| format!("{b:02x}")).collect();
        let path = drafts.join(name);
        // Whoever has it can take long, and meanwhile others can come. So it waits on the disk, not
        // in memory.
        let aside = fs::create_dir_all(drafts)
            .and_then(|()| File::create(&path))
            .map_err(|_| Lost::Full)
            .and_then(|mut into| {
                let mut first = from.by_ref().take(LARGEST_PICTURE);
                io::copy(&mut first, &mut into).map_err(|error| chores::lost(&error))
            });
        let made = match aside {
            // It is larger than the other app said.
            Ok(LARGEST_PICTURE) => {
                let all = with_first(&path, from).map_err(|_| Lost::Unreadable);
                all.map(|all| Source::Stream(Box::new(all)))
            }
            Ok(_) => made(&mut about, &path, &mime),
            Err(why) => Err(why),
        };
        if made.is_err() {
            let _ = fs::remove_file(&path);
        }
        made.map(|source| (about, source))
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
            mime,
            ..About::default()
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

/// What was put into this file, and then the rest. The file goes at once.
fn with_first<R: io::Read>(path: &Path, rest: R) -> io::Result<io::Chain<File, R>> {
    let first = File::open(path)?;
    fs::remove_file(path)?;
    Ok(first.chain(rest))
}

/// Makes what others get of the picture in this file. All of it is in memory for that, so there is
/// only ever one.
fn made(about: &mut About, path: &Path, mime: &str) -> std::result::Result<Source, Lost> {
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let bytes = fs::read(path).map_err(|_| Lost::Unreadable)?;
    // Few others can show these.
    let turns = matches!(mime, "image/heic" | "image/heif");
    // One that this phone can't read goes as it is.
    let Ok(photo) = with_env(|env| photo(env, &bytes, turns)) else {
        return Ok(Source::File(path.to_owned()));
    };
    about.dimensions = Some(format!("{}x{}", photo.size.0, photo.size.1));
    about.thumbnail_size = photo.small.as_ref().map(|small| small.len() as u64);
    if let Some(jpeg) = photo.jpeg {
        fs::write(path, jpeg).map_err(|_| Lost::Full)?;
        about.mime = Some("image/jpeg".into());
        about.name = about.name.as_deref().map(as_jpeg);
    }
    Ok(match photo.small {
        Some(small) => Source::Picture(path.to_owned(), small),
        None => Source::File(path.to_owned()),
    })
}

/// Opens a photo that has been taken. Its name goes at once, and the photo itself once it has
/// been read.
fn taken(path: &Path) -> Option<(About, File)> {
    let file = File::open(path).ok()?;
    let _ = fs::remove_file(path);
    let about = About {
        name: Some("Photo.jpg".into()),
        size: Some(file.metadata().ok()?.len()),
        mime: Some("image/jpeg".into()),
        ..About::default()
    };
    Some((about, file))
}

/// The name of a photo once it is a JPEG.
fn as_jpeg(name: &str) -> String {
    let (start, _) = name.rsplit_once('.').unwrap_or((name, ""));
    format!("{start}.jpg")
}

/// Android's own reader of pictures. None of its sides is longer than `side`: the listener
/// says so before anything is in memory. The pixels of someone's own stay where they can be read,
/// and those of the others where they are drawn from.
fn decode<'local>(
    env: &mut Env<'local>,
    bytes: &[u8],
    side: jint,
    reading: Reading,
) -> Result<Bitmap<'local>> {
    let bytes = env.byte_array_from_slice(bytes)?;
    let bytes = ByteBuffer::wrap(env, &bytes)?;
    let source = ImageDecoder::create_source(env, &bytes)?;
    let listener = PictureListener::new(env, side.into(), code(reading))?;
    ImageDecoder::decode_bitmap(env, &source, &listener)
}

/// What stands in for a picture until it is there. This phone has made it, and it is so small that
/// the main thread draws it, without waiting for a turn.
pub fn stand_in<'local>(env: &mut Env<'local>, file: &Shown) -> Option<Bitmap<'local>> {
    let small = standing::stand_in(file.blurhash.as_deref()?, file.shape)?;
    let drawn = decode(env, &small, 32, Reading::Preview);
    if drawn.is_err() {
        env.exception_clear();
    }
    drawn.ok()
}

fn picture(env: &mut Env, bytes: &[u8], side: jint) -> Result<Picture> {
    let reading = if side >= LARGE {
        Reading::Whole
    } else {
        Reading::Preview
    };
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let picture = decode(env, bytes, side, reading)?;
    let size = picture.get_allocation_byte_count(env)?;
    let size = usize::try_from(size).unwrap_or_default();
    Ok((env.new_global_ref(&picture)?, size))
}

/// What others get of a picture that someone adds.
struct Photo {
    /// As it is shown, so already turned the right way up.
    size: (jint, jint),
    /// In place of what it was.
    jpeg: Option<Vec<u8>>,
    /// Nothing if the picture itself is small enough.
    small: Option<Vec<u8>>,
}

/// Call it only while it is one's [`TURN`].
fn photo(env: &mut Env, bytes: &[u8], turns: bool) -> Result<Photo> {
    let small = decode(env, bytes, SMALL, Reading::Own)?;
    let mut size = measured().ok_or(Error::NullPtr("the size of a picture"))?;
    let mut jpeg = None;
    if turns {
        let whole = decode(env, bytes, JPEG, Reading::Own)?;
        size = shrink(size, JPEG).unwrap_or(size);
        let format = CompressFormat::jpeg(env)?;
        jpeg = Some(compress(env, &whole, &format, 90)?);
    }
    let weight = jpeg.as_ref().map_or(bytes.len(), Vec::len);
    let small = if size.0.max(size.1) > SMALL || weight > LIGHT {
        // A small WebP can have holes, as a PNG has.
        let format = CompressFormat::webp(env)?;
        let small = compress(env, &small, &format, 80)?;
        Some(small).filter(|small| small.len() as u64 <= MAX_THUMBNAIL)
    } else {
        None
    };
    Ok(Photo { size, jpeg, small })
}

fn compress(
    env: &mut Env,
    picture: &Bitmap,
    format: &CompressFormat,
    quality: jint,
) -> Result<Vec<u8>> {
    let out = ByteArrayOutputStream::new(env)?;
    if !picture.compress(env, format, quality, &out)? {
        return Err(Error::NullPtr("a compressed picture"));
    }
    let bytes = out.to_byte_array(env)?;
    env.convert_byte_array(&bytes)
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
    Ok(owned(descriptor))
}

/// The file behind what `detachFd` gave away for good.
#[cfg(unix)]
fn owned(descriptor: jint) -> Option<File> {
    use std::os::fd::FromRawFd as _;
    // SAFETY: the descriptor is open, and nothing else closes it.
    Some(unsafe { File::from_raw_fd(descriptor) })
}

/// The tests of this crate are compiled on Windows too, which has no descriptors.
#[cfg(not(unix))]
fn owned(_descriptor: jint) -> Option<File> {
    None
}

/// What another app hands over. It says now and then how far it is.
struct Foreign {
    desk: Arc<Desk>,
    /// Account and file.
    key: (u64, u64),
    opened: File,
    size: Option<u64>,
    had: u64,
    said: u64,
}

impl io::Read for Foreign {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let count = self.opened.read(into)?;
        self.had += count as u64;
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
    fn save(&self, saving: &Saving, path: &Path) -> Option<Global<Uri<'static>>> {
        let (mut to, at) = with_env(|env| self.create(env, saving)).ok()??;
        let written = File::open(path).and_then(|mut from| io::copy(&mut from, &mut to));
        drop(to);
        let saved = written.is_ok() && with_env(|env| self.publish(env, &at)).is_ok();
        if !saved {
            // Half a file is worse than none. If this fails, Android does it in a week.
            let _ = with_env(|env| self.delete(env, &at));
        }
        saved.then_some(at)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_photo_that_becomes_a_jpeg_is_called_one() {
        assert_eq!(as_jpeg("IMG_0001.HEIC"), "IMG_0001.jpg");
        assert_eq!(as_jpeg("a.b.heif"), "a.b.jpg");
        assert_eq!(as_jpeg("photo"), "photo.jpg");
    }

    /// A card that is full, or whose account is gone, never gets to read it.
    #[test]
    fn a_photo_of_the_camera_goes_with_whoever_has_it() {
        let name = format!("aulora-shot-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        let shot = Shot::new(path.clone());
        assert!(!shot.is_there(), "nobody has taken it yet");
        fs::write(&path, b"").unwrap();
        assert!(!shot.is_there(), "the camera app was only opened");
        fs::write(&path, b"a photo").unwrap();
        assert!(shot.is_there());
        drop(Held::Camera(shot));
        assert!(!path.exists());

        // One that is read is as large as it was, and nothing of it stays.
        fs::write(&path, b"a photo").unwrap();
        let shot = Shot::new(path.clone());
        let (about, mut file) = taken(shot.path()).unwrap();
        assert!(!path.exists());
        drop(shot);
        let mut read = String::new();
        file.read_to_string(&mut read).unwrap();
        assert_eq!((about.size, read.as_str()), (Some(7), "a photo"));
    }

    #[test]
    fn a_picture_that_is_larger_than_it_said_stays_whole() {
        let path = std::env::temp_dir().join(format!("aulora-first-{}", std::process::id()));
        fs::write(&path, "a large ").unwrap();
        let mut all = with_first(&path, &b"picture"[..]).unwrap();
        assert!(!path.exists());
        let mut read = String::new();
        all.read_to_string(&mut read).unwrap();
        assert_eq!(read, "a large picture");
    }
}
