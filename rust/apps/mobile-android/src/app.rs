//! The app while its process lives, on Android's main thread. It passes what happened to
//! the client of `aulora-screens`, carries out what that decides, and draws what it
//! describes. Activities come and go, and rotation needs nothing kept, because all of it is
//! here.

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    ffi::OsStr,
    fs,
    io::ErrorKind,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::mpsc::Sender,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use aulora_account::{Chance, Do, Notes, Now, thread::Net};
use aulora_api::{Id, identity::Device, notifications::PushTarget};
use aulora_api_client::{is_authenticator, is_link};
use aulora_calls::MakeHosts;
use aulora_from_1x_phone::Store as OldStore;
use aulora_media::{engine::TileKey, video::Planes};
use aulora_screens::{
    Client, TURN,
    alerts::{Alert, Version},
    arriving::Disk,
    board::{Wall, Walled},
    calling::{Act, Call, Output, Sound},
    chat::{Board, Hint, Room, Said},
    drive::Goes,
    hiding::UNKEPT,
    input::Change,
    paper::{Format, Page, Typing},
    pictures::{Key, Pictures, What},
    playing::Track,
    reacting::{Picker, Support, Tone},
    stores::Stores,
    unified::Wakers,
    view::{Action, Kind, Shape, Spot, Typed, View as Described},
};
use aulora_ui_android::{
    Host,
    widgets::{say, to_string, toast},
};
use jni::{
    Env,
    errors::{Error, Result},
    objects::{JCharSequence, JObject, JObjectArray},
    refs::{Global, Reference as _},
    sys::{jint, jlong},
};

use crate::{
    android::*,
    call,
    files::{Chosen, Done, Files, Held, Saved, Saving},
    hiding,
    net::{self, PhoneKeys},
    notices::{self, Heard, Touch},
    play,
    reminders::Reminders,
    screen, small, sounds,
    ui::{self, Drawn},
    unified,
};

/// What a server's minimum is compared with. Packages name the version of their release when
/// they are built. With a fixed one, an updated app would be told to update for ever.
pub const VERSION: &str = match option_env!("AULORA_VERSION") {
    Some(version) => version,
    None => "2.0.0",
};

const AUTHORITY: &str = "This phone doesn’t know who issued the server’s certificate, so nothing \
    was sent. If your organization has its own certificate authority, install its certificate in \
    Android’s security settings, then try again.";

// Values of public constants in the Android SDK.
const CONNECTIVITY_SERVICE: &str = "connectivity";
const POWER_SERVICE: &str = "power";
const NOT_RECORDED: &str = "Your screen isn’t shared, because Android didn’t let that start.";
/// Marks the answer of the app where someone picks files.
pub const PICK: jint = 1;
/// The same for the picture of a profile.
pub const PICK_PORTRAIT: jint = 2;
/// The same where someone says what others may see of the phone's screen.
pub const SCREEN: jint = 3;
const ACTION_OPEN_DOCUMENT: &str = "android.intent.action.OPEN_DOCUMENT";
const CATEGORY_OPENABLE: &str = "android.intent.category.OPENABLE";
const EXTRA_ALLOW_MULTIPLE: &str = "android.intent.extra.ALLOW_MULTIPLE";
const EXTRA_INITIAL_INTENTS: &str = "android.intent.extra.INITIAL_INTENTS";
const ACTION_IMAGE_CAPTURE: &str = "android.media.action.IMAGE_CAPTURE";
const EXTRA_OUTPUT: &str = "output";
const ACTION_VIEW: &str = "android.intent.action.VIEW";
const ACTION_SEND: &str = "android.intent.action.SEND";
const NOT_SHARED: &str = "This phone has no app to share it with. Copy it instead.";
const CATEGORY_BROWSABLE: &str = "android.intent.category.BROWSABLE";

const COPIED: &str = "Copied";
const NOT_COPIED: &str = "Couldn’t copy the text";
const EXTRA_TEXT: &str = "android.intent.extra.TEXT";
const NO_PICKER: &str = "No app on this phone can offer files.";
const LOST_PICK: &str =
    "Android closed Aulora while you were choosing, so nothing was added. Please choose again.";
const COVERED: &str =
    "Another app covers the screen, so this doesn’t count. Close that app’s window, and try again.";
const NO_FILES: &str = "You can’t add files here.";
const SAVING: &str = "Saving…";
const SAVED: &str = "Saved in Downloads.";
const NOT_OPENED: &str = "No app on this phone opens this file. It is in Downloads.";
const NO_AUTHENTICATOR: &str = "No authenticator app is on this phone. Type the key into yours.";
const NO_BROWSER: &str = "No app on this phone opens that link";
/// Where people get a newer version, as in 1.x.
const STORE: &str = "https://play.google.com/store/apps/details?id=dev.spwnd.aulora";

/// How long Android waits at most, when somebody leaves the app, until everything is written down.
/// It would call the app stuck after five seconds.
const LAST_WORDS: Duration = Duration::from_secs(1);

/// How often the controls of a player are brought up to date, in milliseconds.
const BEAT: u64 = 250;

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

/// What files are for that someone picks.
#[derive(Clone, Debug)]
pub enum Goal {
    Message(Room),
    /// A card of a board, by its account.
    Card(u64, Id),
    /// The same for Drive.
    Drive(u64, Goes),
}

impl Goal {
    fn account(&self) -> u64 {
        match self {
            Self::Message(room) => room.account,
            Self::Card(account, _) | Self::Drive(account, _) => *account,
        }
    }
}

pub struct App {
    client: RefCell<Client>,
    net: Net,
    /// Nothing here waits for them. They have threads of their own.
    stores: RefCell<Stores<PhoneKeys>>,
    files: Files,
    /// What 1.x has left on this phone. Nothing without a folder for what this app keeps.
    past: Option<Disk>,
    pub playing: play::Desk,
    /// The same as `timer`, while something plays.
    beat: Timer,
    pictures: RefCell<Pictures<Global<Bitmap<'static>>>>,
    /// Where someone picks files for, while they are in another app, and where the camera app
    /// writes a photo if they take one instead.
    picking: RefCell<Option<(Goal, Option<PathBuf>)>>,
    /// The pictures of others in a call. They outlive the views, which Android makes anew when
    /// someone turns the phone.
    stage: RefCell<Vec<Rc<Drawn>>>,
    /// How many there have been.
    tiles: Cell<jlong>,
    /// Whose profile someone picks a picture for.
    portrait: Cell<Option<u64>>,
    /// What another app shares, until someone has chosen where it goes.
    shared: RefCell<Vec<Held>>,
    /// For photos that are being taken. Empty after a start.
    photos: Option<PathBuf>,
    /// What someone chose for calls on this phone.
    tuning: Option<PathBuf>,
    /// Whether they hide the app in the list of open apps.
    hiding: Option<PathBuf>,
    /// Calls [`App::news`] when something wants to happen later, and when that is.
    timer: Timer,
    /// One for each activity that is there. A replacement can start before the old one
    /// ends.
    windows: RefCell<Vec<Rc<Window>>>,
    /// What the client described last.
    view: RefCell<Option<Described>>,
    /// When the phone was asked whether its connection is metered and its battery is low.
    asked: Cell<Option<u64>>,
    /// Where someone was typing, for an activity that takes over.
    cursor: Cell<Option<Cursor>>,
    /// The same for the field of a conversation.
    writing: RefCell<Option<Writing>>,
    /// And for a page of texts that stay. There is no field if nobody was in one.
    field: RefCell<Option<(ui::At, Option<usize>, bool)>>,
    /// Where the list of messages has to go.
    moves: RefCell<Vec<Hint>>,
    /// The file that was saved last, for whoever opens it.
    saved: RefCell<Option<Saved>>,
    context: Global<Context<'static>>,
    notices: notices::Files,
    reminders: Reminders,
    /// The threads of Google's that wait until everything about their push is done.
    pushes: RefCell<Vec<(Option<Id>, Sender<()>)>>,
    /// Those that wait until the server knows that someone doesn't answer.
    declines: RefCell<Vec<Sender<()>>>,
    /// What was logged last about a call that rings without a notice.
    unannounced: RefCell<Option<String>>,
    /// Tells about the network for as long as the process lives.
    _network: Option<Global<NetworkListener<'static>>>,
}

/// The field, the selection in it, and whether the keyboard was open.
type Cursor = (Kind, (jint, jint), bool);
type Writing = (Room, (jint, jint), bool);

struct Timer {
    handler: Global<Handler<'static>>,
    notice: Global<NetNotice<'static>>,
    at: Cell<Option<u64>>,
    /// Comes for the rest of what a server has sent. It isn't `notice`, because another time for
    /// that one takes it back, and nobody else wakes the app for the rest.
    rest: Global<NetNotice<'static>>,
}

impl Timer {
    fn new(env: &mut Env) -> Result<Self> {
        let looper = Looper::get_main_looper(env)?;
        let handler = Handler::new(env, &looper)?;
        let notice = NetNotice::new(env, 0, net::NEWS)?;
        let rest = NetNotice::new(env, 0, net::NEWS)?;
        Ok(Self {
            handler: env.new_global_ref(&handler)?,
            notice: env.new_global_ref(&notice)?,
            at: Cell::new(None),
            rest: env.new_global_ref(&rest)?,
        })
    }

    /// Comes back for the rest after a moment for everything else, such as a tap. Only once,
    /// however often this is called before.
    fn come_back(&self, env: &mut Env) -> Result<()> {
        self.handler.remove_callbacks(env, &self.rest)?;
        let after = TURN.cast_signed();
        self.handler.post_delayed(env, &self.rest, after).map(drop)
    }

    fn set(&self, env: &mut Env, at: Option<u64>) -> Result<()> {
        if self.at.replace(at) == at {
            return Ok(());
        }
        self.handler.remove_callbacks(env, &self.notice)?;
        if let Some(at) = at {
            let after = at.saturating_sub(now(env)?.ticks);
            self.handler
                .post_delayed(env, &self.notice, after.cast_signed())?;
        }
        Ok(())
    }
}

struct Window {
    host: Rc<Host>,
    /// What its screen was built for.
    shape: RefCell<Option<Shape>>,
    /// A call that rings, over all of it.
    card: ui::Card,
    guard: Rc<ui::Guard>,
    /// The call as its page shows it, if that is open.
    page: RefCell<Option<Call>>,
    /// It is the small window over other apps, and whether its screen was built for that.
    is_small: Cell<bool>,
    was_small: Cell<bool>,
    told: small::Told,
    /// Whether Android may take pictures of it for the list of open apps.
    hiding: hiding::Told,
}

pub fn random<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).ok()?;
    Some(bytes)
}

const CHANCE: Chance = Chance {
    unit: || {
        random().map_or(0.5, |bytes| {
            f64::from(u32::from_le_bytes(bytes)) / f64::from(u32::MAX)
        })
    },
    bytes: random,
};

fn now(env: &mut Env) -> Result<Now> {
    Ok(Now {
        ticks: SystemClock::elapsed_realtime(env)?.cast_unsigned(),
        unix: unix(),
    })
}

/// Writes this into Android's log, which the phone's owner can read. Nothing that somebody wrote,
/// and no name and no ID, may be in it.
fn warn(env: &mut Env, words: &str) {
    let written = env.new_string("Aulora").and_then(|tag| {
        let words = env.new_string(words)?;
        Log::w(env, &tag, &words)
    });
    if written.is_err() {
        env.exception_clear();
    }
}

/// The app, if it has started.
pub fn running() -> Option<Rc<App>> {
    APP.with_borrow(Clone::clone)
}

/// By the phone's clock, in Unix milliseconds.
pub fn unix() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| since.as_millis() as i64)
}

/// The app, which starts with its first activity, or with a push.
pub fn start(env: &mut Env, context: &Context) -> Result<Rc<App>> {
    if let Some(app) = running() {
        return Ok(app);
    }
    let folder = private_folder(env, context);
    // Without this thread the main one writes them, as before.
    let notes = Notes::start().unwrap_or_else(|_| Notes::at_once());
    let net = net::start(env, folder.as_deref(), notes.clone())?;
    let stores = net::stores(env, folder.as_deref(), notes)?;
    let files = Files::start(env, context, folder.as_deref())?;
    let device = Device {
        // Such as "Pixel 8". People see it in the list of their sessions.
        name: Build::model(env)?.try_to_string(env)?,
        platform: "android".into(),
    };
    let (mut client, mut first) = Client::new(device, CHANCE, AUTHORITY);
    client.version(VERSION);
    let tuning = folder.as_deref().map(|folder| folder.join("calls"));
    let kept = tuning.as_deref().and_then(kept_text);
    client.use_call_settings(kept.as_deref());
    let hiding = folder.as_deref().map(|folder| folder.join("hiding"));
    let kept = hiding.as_deref().and_then(kept_text);
    client.use_hiding(kept.as_deref());
    match emojis(env) {
        Ok(support) => client.draws_emojis(support),
        // Then all are offered, also those that this phone shows as a box.
        Err(_) => env.exception_clear(),
    }
    if let Some(own) = folder.as_deref().and_then(installation) {
        let wake = net::waker(env, net::CALLS)?;
        client.with_calls(own, engine(env, context), move || {
            wake();
        });
        if cfg!(feature = "calls") {
            client.with_camera();
            client.with_share(None);
        }
    }
    let own = notices::Files::new(folder.as_deref());
    client.use_notices(own.kept().as_deref(), notices::zone(unix()));
    client.use_reminders(own.reminders());
    client.use_zone(notices::zone_name(env)?, notices::offset);
    client.use_region(&notices::region(env)?);
    let context = context.get_application_context(env)?;
    // Before anything asks for an address.
    if let Some(wakers) = wakers(env, &context) {
        first.extend(client.can_be_woken_by(wakers, now(env)?));
    }
    let app = Rc::new(App {
        client: RefCell::new(client),
        net,
        stores: RefCell::new(stores),
        files,
        past: past(env, &context, folder.as_deref())?,
        playing: play::Desk::new(),
        beat: Timer::new(env)?,
        pictures: RefCell::default(),
        picking: RefCell::new(None),
        stage: RefCell::default(),
        tiles: Cell::new(0),
        portrait: Cell::new(None),
        shared: RefCell::default(),
        photos: photo_folder(env, &context),
        tuning,
        hiding,
        timer: Timer::new(env)?,
        writing: RefCell::new(None),
        field: RefCell::new(None),
        moves: RefCell::default(),
        saved: RefCell::default(),
        windows: RefCell::default(),
        view: RefCell::new(None),
        asked: Cell::new(None),
        cursor: Cell::new(None),
        _network: listen(env, &context),
        context: env.new_global_ref(&context)?,
        notices: own,
        reminders: Reminders::new(folder),
        pushes: RefCell::default(),
        declines: RefCell::default(),
        unannounced: RefCell::default(),
    });
    APP.set(Some(app.clone()));
    app.carry_out(env, first)?;
    Ok(app)
}

/// Nothing if Android can't say it. Then it is as it was before.
fn wakers(env: &mut Env, context: &Context) -> Option<Wakers> {
    let found = unified::wakers(env, context);
    if found.is_err() {
        env.exception_clear();
    }
    found.ok()
}

/// Left out of backups and device transfers. The app works without it, and then forgets
/// its sign-ins.
pub fn private_folder(env: &mut Env, context: &Context) -> Option<PathBuf> {
    let path = context
        .get_no_backup_files_dir(env)
        .and_then(|folder| folder.get_absolute_path(env))
        .and_then(|path| path.try_to_string(env));
    if path.is_err() {
        env.exception_clear();
    }
    path.ok().map(PathBuf::from)
}

/// Gives the engine its way to LiveKit and to the phone's sound. A build without it says that it
/// can't make calls, and so does a phone on which libwebrtc can't start.
#[cfg(all(feature = "calls", target_os = "android"))]
fn engine(env: &mut Env, context: &Context) -> Option<MakeHosts> {
    use std::sync::Arc;

    use aulora_media::{
        livekit::trust::trust,
        phone::{Devices, hosts_with},
    };

    use crate::{
        camera::{self, Cameras},
        screen::Screens,
    };

    let started = context.get_application_context(env).and_then(|app| {
        let vm = env.get_java_vm()?.get_raw();
        // SAFETY: the VM lives as long as the process, and the context as long as this call,
        // in which libwebrtc makes a reference of its own. This is the main thread, on which it
        // finds its Java classes.
        Ok(unsafe {
            webrtc_sys::android::ffi::init_android_context(vm.cast(), app.as_raw() as usize)
        })
    });
    if started.is_err() {
        env.exception_clear();
    }
    let has_display = context
        .get_application_context(env)
        .and_then(|app| camera::begin(env, &app).and_then(|()| screen::begin(env, &app)));
    if has_display.is_err() {
        // Then a picture stands as if the phone were upright, and nobody can share the screen.
        env.exception_clear();
    }
    // LiveKit's SDK finds no certificate authorities on Android.
    if !trust(net::AndroidTrust::for_calls) {
        return None;
    }
    let hosts: MakeHosts = Box::new(|control| {
        let devices = Devices {
            camera: Some(Arc::new(Cameras)),
            share: Some(Arc::new(Screens)),
        };
        hosts_with(control, devices)
    });
    started.unwrap_or(false).then_some(hosts)
}

#[cfg(not(all(feature = "calls", target_os = "android")))]
fn engine(_: &mut Env, _: &Context) -> Option<MakeHosts> {
    None
}

/// Nothing if there is no such file. One that can't be read isn't the same: then it's empty.
fn kept_text(file: &Path) -> Option<String> {
    match fs::read_to_string(file) {
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        read => Some(read.unwrap_or_default()),
    }
}

/// Names this installation, by which a server knows which seat in a call is this phone's. It goes
/// with the app.
fn installation(folder: &Path) -> Option<Id> {
    let file = folder.join("installation");
    let known = fs::read_to_string(&file).ok().and_then(Id::new);
    known.or_else(|| {
        let new: [u8; 16] = random()?;
        let new: String = new.iter().map(|byte| format!("{byte:02x}")).collect();
        // Without a place for it, it lasts as long as the app runs.
        let _ = fs::write(&file, &new);
        Id::new(new)
    })
}

/// Which emojis this phone can draw. A sequence that it doesn't know falls apart into several
/// pictures next to each other, so the width counts as well.
fn emojis(env: &mut Env) -> Result<Support> {
    const PIXELS: f32 = 64.;
    let paint = Paint::new(env)?;
    paint.set_text_size(env, PIXELS)?;
    let face = env.new_string("😀")?;
    let width = paint.measure_text(env, &face)?;
    let mut problem = None;
    let support = Support::probe(|text| {
        let drawn = draws(env, &paint, text, width);
        drawn.unwrap_or_else(|error| {
            problem = Some(error);
            false
        })
    });
    match problem {
        Some(error) => Err(error),
        None => Ok(support),
    }
}

fn draws(env: &mut Env, paint: &Paint, text: &str, width: f32) -> Result<bool> {
    let text = env.new_string(text)?;
    Ok(paint.has_glyph(env, &text)? && paint.measure_text(env, &text)? < width * 1.5)
}

/// Looks for what 1.x has left. This app took its place, so it has the same folders, beside the
/// one for what stays out of backups. A push can start the app without a window. Then the sign-ins
/// of 1.x go too if nothing is unsent, because nobody has to see anything before that.
fn past(env: &mut Env, context: &Context, folder: Option<&Path>) -> Result<Option<Disk>> {
    let Some((folder, all)) = folder.and_then(|folder| Some((folder, folder.parent()?))) else {
        return Ok(None);
    };
    let store = OldStore::of_android(&all.join("databases"));
    // Android has always put it there, if it doesn't say.
    let cache = cache_folder(env, context).unwrap_or_else(|| all.join("cache"));
    let wake = net::waker(env, net::NEWS)?;
    let disk = Disk::start(store, all.join("files"), folder, cache, wake);
    Ok(Some(disk))
}

fn cache_folder(env: &mut Env, context: &Context) -> Option<PathBuf> {
    let path = context
        .get_cache_dir(env)
        .and_then(|folder| folder.get_absolute_path(env))
        .and_then(|path| path.try_to_string(env));
    if path.is_err() {
        env.exception_clear();
    }
    path.ok().map(PathBuf::from)
}

/// For photos while they are being taken. What an earlier run left goes.
fn photo_folder(env: &mut Env, context: &Context) -> Option<PathBuf> {
    let folder = cache_folder(env, context)?.join("photos");
    let _ = fs::remove_dir_all(&folder);
    Some(folder)
}

/// Without it, a lost network is noticed a little later.
fn listen(env: &mut Env, context: &Context) -> Option<Global<NetworkListener<'static>>> {
    let listener = register(env, context);
    if listener.is_err() {
        env.exception_clear();
    }
    listener.ok()
}

fn register(env: &mut Env, context: &Context) -> Result<Global<NetworkListener<'static>>> {
    let name = env.new_string(CONNECTIVITY_SERVICE)?;
    let manager = context.get_system_service(env, &name)?;
    let manager = env.cast_local::<ConnectivityManager>(manager)?;
    let looper = Looper::get_main_looper(env)?;
    let handler = Handler::new(env, &looper)?;
    let listener = NetworkListener::new(env, 0, 0)?;
    manager.register_default_network_callback(env, &listener, &handler)?;
    env.new_global_ref(&listener)
}

impl App {
    /// Lets the client decide, does what it says, and draws the outcome.
    fn run(
        self: &Rc<Self>,
        env: &mut Env,
        decide: impl FnOnce(&mut Client, Now) -> Vec<Do>,
    ) -> Result<()> {
        let now = now(env)?;
        let limits = self.limits(env, now);
        let todo = {
            let mut client = self.client.borrow_mut();
            let mut todo = Vec::new();
            if let Some((metered, saving)) = limits {
                todo.extend(client.limits(metered, saving, now));
            }
            todo.extend(decide(&mut client, now));
            todo
        };
        self.carry_out(env, todo)?;
        if !self.client.borrow().is_declining() {
            for done in self.declines.take() {
                // Its thread may have given up.
                let _ = done.send(());
            }
        }
        self.draw(env)?;
        // Also without an activity, because a call goes on without one.
        call::follow(env, self)?;
        self.follow_ring(env)?;
        let beat = play::follow(env, self)?.then_some(now.ticks + BEAT);
        // A bit later than it may, or it would have to wait for another one.
        let again = now.ticks + call::AGAIN + BEAT;
        let beat = beat.or_else(|| call::is_refused().then_some(again));
        self.beat.set(env, beat)?;
        self.load_pictures(env)
    }

    /// A picture that is there. Otherwise it is loaded, and the screen draws itself again
    /// once it has come.
    pub fn picture(&self, key: &Key) -> Option<Rc<Global<Bitmap<'static>>>> {
        self.pictures.borrow_mut().get(key)
    }

    pub fn has_no_picture(&self, key: &Key) -> bool {
        self.pictures.borrow().has_failed(key)
    }

    /// Loads what screens have asked for. A list asks while it lays out its rows, and may not
    /// change then, so it calls this later.
    pub fn load_pictures(self: &Rc<Self>, env: &mut Env) -> Result<()> {
        let wanted = self.pictures.borrow().wanted();
        if wanted.is_empty() {
            return Ok(());
        }
        self.run(env, |client, now| {
            let mut todo = Vec::new();
            for key in wanted {
                let account = key.account;
                let (load, out) = client.load(account, &key.what, key.side.unsigned_abs(), now);
                let owner = client.owner(account).map(str::to_owned);
                if let (Some(load), Some(owner)) = (load, owner) {
                    self.files.show((account, load), owner, key.side);
                }
                self.pictures.borrow_mut().begun(&key, load);
                todo.extend(out);
            }
            todo
        })
    }

    /// Whether the connection is metered, and whether the phone saves its battery. Now and
    /// then, because Android has to be asked for both.
    fn limits(&self, env: &mut Env, now: Now) -> Option<(bool, bool)> {
        const OFTEN: u64 = 30_000;
        let asked = self.asked.get();
        if asked.is_some_and(|asked| now.ticks.saturating_sub(asked) < OFTEN) {
            return None;
        }
        let window = self.newest()?;
        self.asked.set(Some(now.ticks));
        let found = limits(env, window.host.activity.as_ref());
        // Whoever doesn't answer has nothing to spare.
        Some(found.unwrap_or_else(|_| {
            env.exception_clear();
            (true, true)
        }))
    }

    fn carry_out(&self, env: &mut Env, todo: Vec<Do>) -> Result<()> {
        // The stores first: whoever signs out has theirs marked before the sign-in is forgotten.
        let errands = self.client.borrow_mut().errands();
        for errand in errands {
            self.stores.borrow_mut().carry_out(errand);
        }
        for one in todo {
            match one {
                Do::Browse(page) => self.browse(env, &page),
                order => self.net.order(order),
            }
        }
        let (errands, chores, alerts, wake) = {
            let mut client = self.client.borrow_mut();
            let alerts = client.alerts();
            (client.errands(), client.chores(), alerts, client.wake())
        };
        for chore in chores {
            self.files.carry_out(chore);
        }
        for errand in errands {
            self.stores.borrow_mut().carry_out(errand);
        }
        let mut wake = wake;
        let mut alerts = VecDeque::from(alerts);
        // The reminders that Android has taken or refused, and those that it has lost.
        let (mut given, mut gone) = (Vec::new(), Vec::<String>::new());
        loop {
            let Some(alert) = alerts.pop_front() else {
                // First the words for a restart of the phone. Only with them it is all done.
                let is_kept = self.reminders.keep(env);
                if given.is_empty() && gone.is_empty() {
                    break;
                }
                let now = now(env)?;
                let mut client = self.client.borrow_mut();
                for (one, is_there) in given.drain(..) {
                    client.reminded(&one, is_there && is_kept, now);
                }
                for id in gone.drain(..) {
                    client.taken_back(&id, now);
                }
                alerts.extend(client.alerts());
                wake = client.wake();
                continue;
            };
            let version = match &alert {
                Alert::Later(at, notice) => Some(Version::of(*at, notice)),
                _ => None,
            };
            let back = match &alert {
                Alert::TakeBack(id) => Some(id.clone()),
                _ => None,
            };
            if let Alert::List(text) = &alert {
                let is_written = self.notice_files().list(text);
                let now = now(env)?;
                let mut client = self.client.borrow_mut();
                client.listed(is_written, now);
                // What has waited for the list.
                alerts.extend(client.alerts());
                wake = client.wake();
            }
            if let Alert::Keep(text) = &alert {
                let is_written = self.notice_files().keep(text);
                let now = now(env)?;
                let mut client = self.client.borrow_mut();
                client.kept_notices(is_written, now);
                wake = client.wake();
            }
            let is_notice = matches!(alert, Alert::Show(_));
            // One notice that Android refuses must not take the rest with it.
            let is_done = notices::carry_out(env, self, alert).is_ok();
            given.extend(version.map(|one| (one, is_done)));
            // If this failed, the next start tries it again.
            gone.extend(back.filter(|_| is_done));
            if !is_done {
                let why = net::thrown(env).unwrap_or_default();
                env.exception_clear();
                if is_notice {
                    warn(
                        env,
                        &format!("Android refused a notice: {}", why.join(", ")),
                    );
                }
            }
        }
        self.timer.set(env, wake)
    }

    /// Opens the page in whatever browser the person uses, never in a view of the app.
    fn browse(&self, env: &mut Env, page: &str) {
        let Some(window) = self.newest() else {
            return;
        };
        if !open_page(env, window.host.activity.as_ref(), page) {
            let todo = self.client.borrow_mut().no_browser();
            for one in todo {
                self.net.order(one);
            }
        }
    }

    fn newest(&self) -> Option<Rc<Window>> {
        self.windows.borrow().last().cloned()
    }

    /// Has 1.x's sign-ins removed, and our copy of its messages if nobody needs it any more.
    fn leave_1x(&self, messages: bool) {
        if let Some(past) = &self.past {
            past.leave(messages);
        }
    }

    /// Has everything removed that 1.x still has of a deleted account.
    fn forget_1x(&self, user: &Id, address: &str) {
        if let Some(past) = &self.past {
            past.forget(user.as_str(), address);
        }
    }

    fn draw(self: &Rc<Self>, env: &mut Env) -> Result<()> {
        let view = self.client.borrow_mut().view();
        self.view.replace(view.clone());
        let client = self.client.borrow();
        self.pictures
            .borrow_mut()
            .retain(|number| client.has(number));
        drop(client);
        let Some(window) = self.newest() else {
            // A call goes on without a screen. What was meant for this moment would all be said
            // at once when someone comes back, and only where a list goes still matters then.
            let hints = self.client.borrow_mut().hints();
            for hint in hints {
                match hint {
                    // Whoever listens hears who comes and goes.
                    Hint::Cue(cue, volume) => sounds::cue(cue, volume),
                    Hint::KeepCalls(text) => self.keep_calls(&text),
                    Hint::KeepHiding(text) => {
                        self.keep_hiding(&text);
                    }
                    // Nobody has to see this, and it isn't said again in this run.
                    Hint::Leave1x { messages } => self.leave_1x(messages),
                    Hint::Forget1x { user, address } => self.forget_1x(&user, &address),
                    hint if is_move(&hint) => self.moves.borrow_mut().push(hint),
                    _ => {}
                }
            }
            return Ok(());
        };
        // Until the sign-ins are here, Android's launch window stays.
        let Some(view) = view else {
            return Ok(());
        };
        let hints = self.client.borrow_mut().hints();
        let mut after = Vec::new();
        for hint in hints {
            match hint {
                Hint::Say(_)
                | Hint::Copy(_)
                | Hint::CopySecret(_)
                | Hint::Share(_)
                | Hint::Authenticator(_)
                | Hint::Picture(_)
                | Hint::Files(..)
                | Hint::Open(_)
                | Hint::Save { .. }
                | Hint::OpenSaved(..)
                | Hint::Choose(..)
                | Hint::Shared(_)
                | Hint::Store
                | Hint::Tick
                | Hint::Microphone
                | Hint::Camera
                | Hint::TakeSound
                | Hint::KeepHiding(_)
                | Hint::Screen => {
                    after.push(hint);
                }
                Hint::Cue(cue, volume) => sounds::cue(cue, volume),
                Hint::KeepCalls(text) => self.keep_calls(&text),
                Hint::Leave1x { messages } => self.leave_1x(messages),
                Hint::Forget1x { user, address } => self.forget_1x(&user, &address),
                Hint::Rested => {}
                to => self.moves.borrow_mut().push(to),
            }
        }
        let hides = self.client.borrow().hides_itself();
        window.hiding.follow(env, &window.host.activity, hides);
        let is_small = window.is_small.get();
        let is_in_call = self.call().is_some_and(|call| call.is_on());
        let may_float = self.client.borrow().may_float();
        if is_small && !(view.shape.call && is_in_call && may_float) {
            // The call is over, asks something, or its workspace has turned such windows off.
            // Whoever opens the app finds out, and nothing else fits in there.
            window.host.activity.finish(env)?;
        }
        window.guard.look(env, &window.host)?;
        let old = window.shape.replace(Some(view.shape.clone()));
        let is_first = old.is_none();
        let is_alike = window.was_small.replace(is_small) == is_small;
        if is_alike && old.is_some_and(|old| ui::is_same(&old, &view.shape)) {
            window.host.refresh(env)?;
        } else {
            ui::show(env, &window.host, self, &view, is_small)?;
            window.card.is_gone();
            if !is_first && !window.host.is_by_hand() {
                window.guard.came(env, &window.host)?;
            }
        }
        let page = self.call().filter(|_| view.shape.call);
        let before = window.page.replace(page.clone());
        if let (Some(before), Some(page)) = (before, page)
            && !page.keeps_buttons(&before)
        {
            window.guard.came(env, &window.host)?;
        }
        if !view.shape.call && !self.stage.borrow().is_empty() {
            // Nobody sees them any more.
            self.see(&[]);
        }
        // The call has all of that on its own screen.
        let call = self.call().filter(|_| !view.shape.call);
        let line = call.map(|call| call.line());
        window.host.show_line(env, line.as_deref())?;
        let activity = &window.host.activity;
        let wish = self.call().filter(|_| view.shape.call && may_float);
        let wish = wish.as_ref().and_then(small::wish);
        window.told.follow(env, activity, wish);
        screen::follow(env, self.call().and_then(|call| call.screen));
        // There is a notice of it, and the card would cover all of a small window.
        let ringing = self.client.borrow().ringing().filter(|_| !is_small);
        let spoken = ringing.as_ref().map(ui::ringing_spoken);
        let is_new = window
            .card
            .show(env, &window.host, (self, &window.guard), ringing)?;
        if let Some(spoken) = spoken.filter(|_| is_new) {
            after.push(Hint::Say(spoken));
        }
        for hint in after {
            let text = match hint {
                Hint::Copy(text) => copied(env, activity.as_ref(), &text, false).to_owned(),
                Hint::CopySecret(text) => {
                    copied(env, activity.as_ref(), text.expose(), true).to_owned()
                }
                Hint::Share(text) => {
                    if share(env, activity.as_ref(), text.expose()).is_ok() {
                        continue;
                    }
                    env.exception_clear();
                    NOT_SHARED.to_owned()
                }
                Hint::Authenticator(address) => {
                    let address = address.expose();
                    if is_authenticator(address)
                        && open_address(env, activity.as_ref(), address).is_ok()
                    {
                        continue;
                    }
                    env.exception_clear();
                    NO_AUTHENTICATOR.to_owned()
                }
                Hint::Picture(account) => {
                    self.choose_portrait(env, account)?;
                    continue;
                }
                // Android has one way to all of them.
                Hint::Files(account, goes, _) => {
                    self.attach(env, &Goal::Drive(account, goes))?;
                    continue;
                }
                Hint::Open(address) => {
                    if open_page(env, activity.as_ref(), &address) {
                        continue;
                    }
                    NO_BROWSER.to_owned()
                }
                Hint::KeepHiding(text) => {
                    if !self.keep_hiding(&text) {
                        self.run(env, |client, _| {
                            client.inform(UNKEPT);
                            vec![]
                        })?;
                    }
                    continue;
                }
                Hint::Say(text) => text,
                Hint::Tick => {
                    // A value of `HapticFeedbackConstants`. Android asks the person's settings.
                    const CONTEXT_CLICK: jint = 6;
                    let view = activity.get_window(env)?.get_decor_view(env)?;
                    view.perform_haptic_feedback(env, CONTEXT_CLICK)?;
                    continue;
                }
                Hint::Microphone => {
                    call::ask_for_microphone(env, self, activity)?;
                    continue;
                }
                Hint::TakeSound => {
                    call::take_back(env, self)?;
                    continue;
                }
                Hint::Camera => {
                    call::ask_for_camera(env, self, activity)?;
                    continue;
                }
                Hint::Screen => {
                    if screen::ask(env, activity).is_err() {
                        env.exception_clear();
                        self.screen_answered(env, 0, &Intent::null())?;
                    }
                    continue;
                }
                Hint::Store => {
                    if open_page(env, activity.as_ref(), STORE) {
                        continue;
                    }
                    NO_BROWSER.to_owned()
                }
                Hint::Save {
                    account,
                    file,
                    name,
                    mime,
                    ..
                } => {
                    self.save(env, account, &file, (name, mime))?;
                    continue;
                }
                Hint::OpenSaved(account, file) => {
                    let saved = self.saved.borrow();
                    let what = What::message(&file);
                    let saved = saved
                        .as_ref()
                        .filter(|own| (own.account, &own.what) == (account, &what));
                    let Some(saved) = saved else { continue };
                    if open_saved(env, activity.as_ref(), saved).is_ok() {
                        continue;
                    }
                    env.exception_clear();
                    NOT_OPENED.to_owned()
                }
                // The phone's own app for files has the photos too.
                Hint::Choose(account, card, _) => {
                    self.attach(env, &Goal::Card(account, card))?;
                    continue;
                }
                Hint::Shared(room) => {
                    let files = self.shared.take();
                    self.add(env, &Goal::Message(room), files)?;
                    continue;
                }
                _ => continue,
            };
            let view = activity.get_window(env)?.get_decor_view(env)?;
            say(env, &view, &text)?;
        }
        if !self.client.borrow().is_sharing() {
            // They have gone where they should, or someone went back.
            self.shared.borrow_mut().clear();
        }
        Ok(())
    }

    /// Where the list of this room has to go now.
    pub fn moves(&self, room: &Room) -> Vec<Hint> {
        let mut all = self.moves.take();
        all.retain(|hint| {
            matches!(
                hint,
                Hint::Show(own, _) | Hint::End(own) | Hint::Write(own) | Hint::Ask(own, _)
                    if own == room
            )
        });
        all
    }

    pub fn wall(&self, account: u64, board: &Id) -> Option<Wall> {
        self.client.borrow_mut().wall(account, board)
    }

    /// One card of a board.
    pub fn walled(&self, account: u64, board: &Id, column: &str, at: usize) -> Option<Walled> {
        self.client.borrow().walled(account, board, column, at)
    }

    pub fn show_column(
        self: &Rc<Self>,
        env: &mut Env,
        (account, board): (u64, &Id),
        column: &str,
    ) -> Result<()> {
        self.run(env, |client, _| {
            client.show_column(account, board, column);
            Vec::new()
        })
    }

    /// Somebody let a card go above these rows of a column.
    pub fn drop_card(
        self: &Rc<Self>,
        env: &mut Env,
        (account, board): (u64, &Id),
        card: &Id,
        to: (&str, &[jlong]),
    ) -> Result<()> {
        self.run(env, |client, now| {
            client.drop_card(account, board, card, to, now)
        })
    }

    pub fn choose_day(self: &Rc<Self>, env: &mut Env, day: &str) -> Result<()> {
        self.run(env, |client, now| client.choose_day(day, now))
    }

    pub fn board(&self, env: &mut Env, room: &Room) -> Result<Option<Board>> {
        let now = now(env)?;
        Ok(self.client.borrow_mut().board(room, now))
    }

    /// One row of a room.
    pub fn said(&self, room: &Room, at: usize) -> Option<Said> {
        self.client.borrow().said(room, at)
    }

    pub fn write(self: &Rc<Self>, env: &mut Env, room: &Room, text: String) -> Result<()> {
        self.run(env, |client, now| client.write(room, text, now))
    }

    pub fn send(self: &Rc<Self>, env: &mut Env, room: &Room) -> Result<()> {
        self.run(env, |client, now| client.send(room, now))
    }

    /// Lets someone pick files in the phone's own app for that, which has the photos too.
    pub fn attach(self: &Rc<Self>, env: &mut Env, goal: &Goal) -> Result<()> {
        let Some(window) = self.newest() else {
            return Ok(());
        };
        self.picking.replace(Some((goal.clone(), None)));
        let activity = &window.host.activity;
        if !call::can_take_photo(env, activity)? && call::ask_for_photo(env, activity)? {
            return Ok(());
        }
        self.attach_now(env)
    }

    /// The same, once it is known whether someone can take a photo.
    pub fn attach_now(self: &Rc<Self>, env: &mut Env) -> Result<()> {
        // Nobody waits for it if the process ended meanwhile.
        let (Some(window), Some((goal, _))) = (self.newest(), self.picking.take()) else {
            return Ok(());
        };
        let activity = &window.host.activity;
        let can = call::can_take_photo(env, activity)?;
        // Without a place for a photo there are still the files.
        let photo = self.photos.as_ref().filter(|_| can).and_then(|folder| {
            let name = random::<16>()?.map(|byte| format!("{byte:02x}")).concat();
            Some(folder.join(name))
        });
        // A file has one next version.
        let several = !matches!(goal, Goal::Drive(_, Goes::Version(..)));
        if pick(env, activity, photo.as_deref(), several).is_ok() {
            self.picking.replace(Some((goal.clone(), photo)));
            // The server says how large a file can be, while someone chooses.
            return self.run(env, |client, now| client.choosing(goal.account(), now));
        }
        env.exception_clear();
        self.run(env, |client, _| {
            client.inform(NO_PICKER);
            Vec::new()
        })
    }

    /// The other app names what someone picked there. The camera app names nothing, and has
    /// written the photo. `is_done` is false if they came back without anything.
    pub fn picked(self: &Rc<Self>, env: &mut Env, intent: &Intent, is_done: bool) -> Result<()> {
        let Some(window) = self.newest() else {
            return Ok(());
        };
        let Some((goal, photo)) = self.picking.take() else {
            return self.lost_pick(env, is_done);
        };
        let mut found = if is_done && !intent.is_null() {
            named(env, window.host.activity.as_ref(), intent)?
        } else {
            Vec::new()
        };
        if let Some(photo) = photo {
            let is_there = photo.metadata().is_ok_and(|file| file.len() > 0);
            if is_done && found.is_empty() && is_there {
                found.push(Held::Camera(photo));
            } else {
                // It isn't there either if nobody opened the camera.
                let _ = fs::remove_file(photo);
            }
        }
        self.add(env, &goal, found)
    }

    /// Nobody knows any more what it was for, because Android has ended the process behind the
    /// other app. Whoever came back without anything misses nothing.
    fn lost_pick(self: &Rc<Self>, env: &mut Env, is_done: bool) -> Result<()> {
        if !is_done {
            return Ok(());
        }
        self.run(env, |client, _| {
            client.inform(LOST_PICK);
            Vec::new()
        })
    }

    /// Somebody pasted or dropped these files into a message, or their keyboard has a picture for
    /// it. They go the same way as picked ones, with the same question about their place. `may`
    /// is false if the message can't have any.
    pub fn hand(
        self: &Rc<Self>,
        env: &mut Env,
        room: &Room,
        found: Vec<Held>,
        may: bool,
    ) -> Result<()> {
        if !may {
            return self.run(env, |client, _| {
                client.inform(NO_FILES);
                Vec::new()
            });
        }
        // The server says how large a file can be.
        self.run(env, |client, now| client.choosing(room.account, now))?;
        self.add(env, &Goal::Message(room.clone()), found)
    }

    fn choose_portrait(self: &Rc<Self>, env: &mut Env, account: u64) -> Result<()> {
        let Some(window) = self.newest() else {
            return Ok(());
        };
        if pick_picture(env, &window.host.activity).is_ok() {
            self.portrait.set(Some(account));
            return Ok(());
        }
        env.exception_clear();
        self.run(env, |client, _| {
            client.inform(NO_PICKER);
            Vec::new()
        })
    }

    /// Someone came back from picking a picture for their profile, if `is_done` with one.
    pub fn portrait(self: &Rc<Self>, env: &mut Env, intent: &Intent, is_done: bool) -> Result<()> {
        let Some(window) = self.newest() else {
            return Ok(());
        };
        let Some(account) = self.portrait.take() else {
            return self.lost_pick(env, is_done);
        };
        if is_done && !intent.is_null() {
            let found = named(env, window.host.activity.as_ref(), intent)?;
            if let Some(Held::App(from)) = found.into_iter().next() {
                self.files.take_portrait(account, from);
            }
        }
        Ok(())
    }

    /// Adds these files to what someone writes, or to a card.
    fn add(self: &Rc<Self>, env: &mut Env, goal: &Goal, found: Vec<Held>) -> Result<()> {
        let mut chosen = Vec::new();
        self.run(env, |client, now| {
            let mut todo = Vec::new();
            // Another app can hand over several, even if it was asked for one.
            if let Goal::Drive(_, goes) = goal
                && !client.takes_together(goes, found.len())
            {
                return todo;
            }
            let owner = client.owner(goal.account()).map(str::to_owned);
            let most = client.largest(goal.account());
            for from in found {
                let (Some(owner), Some(random)) = (&owner, random()) else {
                    break;
                };
                // Only the other thread asks what it is called.
                let name = "File".to_owned();
                let (file, out) = match goal {
                    Goal::Message(room) => client.attach(room, name, now),
                    Goal::Card(account, card) => {
                        (client.attach_to_card(*account, card, name), Vec::new())
                    }
                    Goal::Drive(account, goes) => {
                        (client.add_file(*account, goes, name), Vec::new())
                    }
                };
                todo.extend(out);
                let Some(file) = file else { break };
                chosen.push(Chosen {
                    account: goal.account(),
                    file,
                    owner: owner.clone(),
                    from,
                    most,
                    random,
                });
            }
            todo
        })?;
        for one in chosen {
            self.files.take(one);
        }
        Ok(())
    }

    /// Another app shares text or files. Someone chooses where they go, and meanwhile the files
    /// stay where they are: Android lets the app read them as long as this activity is there.
    pub fn share(self: &Rc<Self>, env: &mut Env, intent: &Intent) -> Result<()> {
        let Some(window) = self.newest() else {
            return Ok(());
        };
        let name = env.new_string(EXTRA_TEXT)?;
        let text = intent.get_char_sequence_extra(env, &name)?;
        let text = if text.is_null() {
            None
        } else {
            Some(to_string(env, &text)?).filter(|text| !text.trim().is_empty())
        };
        let files = named(env, window.host.activity.as_ref(), intent)?;
        if text.is_none() && files.is_empty() {
            return Ok(());
        }
        let count = files.len();
        self.shared.replace(files);
        self.run(env, |client, now| client.share(text, count, now))
    }

    /// Whether a reply in a thread goes to its channel as well.
    pub fn also(self: &Rc<Self>, env: &mut Env, room: &Room, on: bool) -> Result<()> {
        self.run(env, |client, _| {
            client.also(room, on);
            Vec::new()
        })
    }

    pub fn take_out(self: &Rc<Self>, env: &mut Env, room: &Room, file: u64) -> Result<()> {
        self.run(env, |client, now| client.take_out(room.account, file, now))
    }

    /// Someone sends a file although it says where it was taken.
    pub fn send_anyway(self: &Rc<Self>, env: &mut Env, room: &Room, file: u64) -> Result<()> {
        self.run(env, |client, now| {
            client.send_anyway(room.account, file, now)
        })
    }

    pub fn try_again(self: &Rc<Self>, env: &mut Env, room: &Room, file: u64) -> Result<()> {
        self.run(env, |client, now| client.try_again(room.account, file, now))
    }

    fn save(
        self: &Rc<Self>,
        env: &mut Env,
        account: u64,
        what: &What,
        (name, mime): (String, Option<String>),
    ) -> Result<()> {
        self.run(env, |client, now| {
            let (load, out) = client.load(account, what, 0, now);
            let owner = client.owner(account).map(str::to_owned);
            if let (Some(load), Some(owner)) = (load, owner) {
                client.inform(SAVING);
                self.files.save(Saving {
                    account,
                    load,
                    what: what.clone(),
                    owner,
                    name,
                    mime,
                });
            }
            out
        })
    }

    pub fn cancel(self: &Rc<Self>, env: &mut Env, room: &Room) -> Result<()> {
        self.run(env, |client, now| client.cancel(room, now))
    }

    /// Where the caret is in the field, as Android counts.
    pub fn caret(self: &Rc<Self>, env: &mut Env, room: &Room, caret: Option<jint>) -> Result<()> {
        let caret = caret.and_then(|caret| usize::try_from(caret).ok());
        self.run(env, |client, now| client.caret(room, caret, now))
    }

    /// Takes one of the names that are offered.
    pub fn complete(self: &Rc<Self>, env: &mut Env, room: &Room, at: usize) -> Result<()> {
        self.run(env, |client, now| client.complete(room, at, now))
    }

    /// The end of this row is the last in view.
    pub fn look(self: &Rc<Self>, env: &mut Env, room: &Room, last: Option<jlong>) -> Result<()> {
        self.run(env, |client, now| client.look(room, last, now))
    }

    pub fn wants_look(&self, room: &Room) -> bool {
        self.client.borrow().wants_look(room)
    }

    /// Loads more where someone is near one end of the list, if there is any.
    pub fn near(self: &Rc<Self>, env: &mut Env, room: &Room, start: bool, end: bool) -> Result<()> {
        let (start, end) = {
            let client = self.client.borrow();
            (
                start && client.has_older(room),
                end && client.has_newer(room),
            )
        };
        if !start && !end {
            return Ok(());
        }
        self.run(env, |client, now| {
            let mut todo = Vec::new();
            if start {
                todo.extend(client.near_start(room, now));
            }
            if end {
                todo.extend(client.near_end(room, now));
            }
            todo
        })
    }

    pub fn has_newer(&self, room: &Room) -> bool {
        self.client.borrow().has_newer(room)
    }

    pub fn place(&self, room: &Room) -> Option<(jlong, f32)> {
        self.client.borrow().reading(room)
    }

    pub fn leave_place(&self, room: &Room, top: Option<(jlong, f32)>) {
        self.client.borrow_mut().leave_reading(room, top);
    }

    pub fn leave_writing(&self, writing: Writing) {
        self.writing.replace(Some(writing));
    }

    /// Where someone was writing in this room, for an activity that takes over.
    pub fn take_writing(&self, room: &Room) -> Option<((jint, jint), bool)> {
        let (own, cursor, keyboard) = self.writing.take()?;
        (own == *room).then_some((cursor, keyboard))
    }

    /// The call that someone is in, or what became of the last one.
    pub fn call(&self) -> Option<Call> {
        self.client.borrow().call()
    }

    /// These pictures of the call are on the screen now, in these sizes in pixels.
    pub fn see(&self, wanted: &[(TileKey, (u32, u32))]) {
        let all = self.stage.borrow().clone();
        self.client.borrow_mut().see(wanted, |tile| {
            match all.iter().find(|drawn| drawn.tile == *tile) {
                Some(drawn) => drawn.sink(),
                None => Box::new(|_: Planes<'_>| {}),
            }
        });
        self.stage
            .borrow_mut()
            .retain(|drawn| wanted.iter().any(|(tile, _)| *tile == drawn.tile));
    }

    /// What draws the pictures of this tile, which may be there from an earlier view.
    pub fn draws(&self, env: &mut Env, tile: &TileKey) -> Result<Rc<Drawn>> {
        let mut stage = self.stage.borrow_mut();
        if let Some(drawn) = stage.iter().find(|drawn| drawn.tile == *tile) {
            return Ok(drawn.clone());
        }
        let last = self.tiles.get() + 1;
        self.tiles.set(last);
        let drawn = Rc::new(Drawn::new(env, last, tile.clone())?);
        stage.push(drawn.clone());
        Ok(drawn)
    }

    /// The same by its number.
    pub fn drawn(&self, number: jlong) -> Option<Rc<Drawn>> {
        let stage = self.stage.borrow();
        stage.iter().find(|drawn| drawn.number == number).cloned()
    }

    /// Someone has said whether others may see the phone's screen.
    pub fn screen_answered(
        self: &Rc<Self>,
        env: &mut Env,
        result: jint,
        intent: &Intent,
    ) -> Result<()> {
        // A value of `Activity`.
        const RESULT_OK: jint = -1;
        let is_yes = result == RESULT_OK;
        if is_yes {
            screen::claim();
            call::follow(env, self)?;
        }
        let allowed = screen::answered(env, result, intent);
        let mut counts = false;
        self.run(env, |client, now| {
            if is_yes && !allowed {
                client.inform(NOT_RECORDED);
            }
            let (todo, own) = client.screen(allowed, now);
            counts = own;
            todo
        })?;
        if is_yes && !counts {
            screen::give_back(env);
            call::follow(env, self)?;
        }
        Ok(())
    }

    /// The activity that is there, if there is one.
    pub fn front(&self) -> Option<Rc<Host>> {
        self.newest().map(|window| window.host.clone())
    }

    /// False if it only counts until the app ends.
    fn keep_hiding(&self, text: &str) -> bool {
        let file = self.hiding.as_deref();
        file.is_some_and(|file| net::replace(file, text.as_bytes()).is_ok())
    }

    fn keep_calls(&self, text: &str) {
        if let Some(file) = &self.tuning {
            // Without any room left, it counts until the app ends.
            let _ = net::replace(file, text.as_bytes());
        }
    }

    /// Rings exactly while the client says so.
    fn follow_ring(&self, env: &mut Env) -> Result<()> {
        let ringing = self.client.borrow().ringing();
        let host = self.front();
        let context: Option<&Context> = host.as_ref().map(|host| host.activity.as_ref());
        let is_loud = ringing.is_some_and(|ringing| ringing.makes_sound);
        let state = self.client.borrow().unannounced_ring();
        if *self.unannounced.borrow() != state {
            if let Some(state) = &state {
                warn(env, &format!("a call rings without a notice: {state}"));
            }
            self.unannounced.replace(state);
        }
        sounds::ring(env, context, is_loud)
    }

    /// The engine has something to do or to show.
    pub fn calls_work(self: &Rc<Self>, env: &mut Env) -> Result<()> {
        self.run(env, |client, now| client.calls_work(now))
    }

    /// Something in the call that there is.
    pub fn act_in_call(self: &Rc<Self>, env: &mut Env, act: Act) -> Result<()> {
        match self.call() {
            Some(call) => self.act(env, &Action::Call(call.account, act), &Typed::default()),
            None => Ok(()),
        }
    }

    /// Goes to the screen of the call.
    pub fn open_call(self: &Rc<Self>, env: &mut Env) -> Result<()> {
        match self.call() {
            Some(call) => self.act(env, &Action::OpenCall(call.account), &Typed::default()),
            None => Ok(()),
        }
    }

    /// The call can't go on, and `why` is what someone reads about it.
    pub fn leave_call(self: &Rc<Self>, env: &mut Env, why: Option<&str>) -> Result<()> {
        self.act_in_call(env, Act::Leave)?;
        self.run(env, |client, _| {
            if let Some(why) = why {
                client.inform(why);
            }
            Vec::new()
        })
    }

    pub fn call_sound(self: &Rc<Self>, env: &mut Env, sound: Sound) -> Result<()> {
        self.run(env, |client, now| client.call_sound(sound, now))
    }

    pub fn outputs(
        self: &Rc<Self>,
        env: &mut Env,
        outputs: Vec<Output>,
        current: Option<jint>,
    ) -> Result<()> {
        self.run(env, |client, _| {
            client.outputs(outputs, current);
            Vec::new()
        })
    }

    pub fn microphone(self: &Rc<Self>, env: &mut Env, allowed: bool) -> Result<()> {
        self.run(env, |client, now| client.microphone(allowed, now))
    }

    pub fn camera(self: &Rc<Self>, env: &mut Env, allowed: bool) -> Result<()> {
        self.run(env, |client, now| client.camera(allowed, now))
    }

    /// Whether the sentences about a transcript can be read now. Nothing is drawn, because that
    /// is going on.
    pub fn notice_shown(&self, shown: bool) {
        self.client.borrow_mut().notice_shown(shown);
    }

    /// What someone writes on this screen. Nothing if that is gone.
    pub fn page(&self, env: &mut Env, at: &ui::At) -> Result<Option<Page>> {
        let now = now(env)?;
        let client = self.client.borrow();
        let page = at.as_ref();
        Ok(page.and_then(|(account, paper)| client.page(*account, paper, now)))
    }

    /// Its fields were built, and have nothing in them yet.
    pub fn page_is_new(&self, at: &ui::At) {
        if let Some((account, paper)) = at {
            self.client.borrow_mut().page_is_new(*account, paper);
        }
    }

    /// The field has this now.
    pub fn wrote(
        self: &Rc<Self>,
        env: &mut Env,
        at: &ui::At,
        field: usize,
        typing: Typing,
    ) -> Result<()> {
        match at {
            Some((account, paper)) => self.run(env, |client, now| {
                client.wrote_page((*account, paper, field), typing, now)
            }),
            None => Ok(()),
        }
    }

    /// Only the caret or the selection moved.
    pub fn chose(&self, at: &ui::At, field: usize, chosen: Range<usize>) {
        if let Some((account, paper)) = at {
            let mut client = self.client.borrow_mut();
            client.chose((*account, paper, field), chosen);
        }
    }

    /// What a button for Markdown changes in the field. Nothing while a word is being composed.
    pub fn mark(&self, at: &ui::At, field: usize, format: Format) -> Option<Change> {
        let (account, paper) = at.as_ref()?;
        let mut client = self.client.borrow_mut();
        client.mark((*account, paper, field), format)
    }

    pub fn take_offer(
        self: &Rc<Self>,
        env: &mut Env,
        at: &ui::At,
        field: usize,
        name: &str,
    ) -> Result<()> {
        match at {
            Some((account, paper)) => self.run(env, |client, now| {
                client.take_offer((*account, paper, field), name, now)
            }),
            None => Ok(()),
        }
    }

    pub fn leave_field(&self, at: &ui::At, field: Option<usize>, keyboard: bool) {
        self.field.replace(Some((at.clone(), field, keyboard)));
    }

    /// Where someone was writing on this screen, for an activity that takes over.
    /// Nothing for a screen that someone has just opened.
    pub fn take_field(&self, at: &ui::At) -> Option<(Option<usize>, bool)> {
        let (own, field, keyboard) = self.field.take()?;
        (own == *at).then_some((field, keyboard))
    }

    /// What a screen should show now.
    pub fn view(&self) -> Option<Described> {
        self.view.borrow().clone()
    }

    pub fn leave_spot(&self, spot: Spot, top: Option<(jlong, f32)>) {
        self.client.borrow_mut().leave_spot(spot, top);
    }

    /// Where someone was in a list that they come back to.
    pub fn spot(&self, spot: Spot) -> Option<(jlong, f32)> {
        self.client.borrow().spot(spot)
    }

    /// What was typed before, for a field that may show it again.
    pub fn typed(&self, kind: Kind) -> String {
        self.client.borrow().typed(kind).to_owned()
    }

    pub fn remember(&self, typed: &Typed) {
        self.client.borrow_mut().remember(typed);
    }

    pub fn leave_cursor(&self, kind: Kind, cursor: (jint, jint), keyboard: bool) {
        self.cursor.set(Some((kind, cursor, keyboard)));
    }

    pub fn take_cursor(&self) -> Option<Cursor> {
        self.cursor.take()
    }

    /// What is in the field of the search.
    pub fn searched(&self) -> String {
        self.client.borrow().searched().to_owned()
    }

    /// What the emoji screen shows, while it is open.
    pub fn picker<T>(&self, read: impl FnOnce(&Picker) -> T) -> Option<T> {
        self.client.borrow().picker().map(read)
    }

    pub fn find_emoji(self: &Rc<Self>, env: &mut Env, words: &str) -> Result<()> {
        self.run(env, |client, now| {
            client.find_emoji(words, now);
            Vec::new()
        })
    }

    pub fn emoji_columns(self: &Rc<Self>, env: &mut Env, columns: usize) -> Result<()> {
        self.run(env, |client, _| {
            client.emoji_columns(columns);
            Vec::new()
        })
    }

    pub fn emoji_tone(self: &Rc<Self>, env: &mut Env, tone: Option<Tone>) -> Result<()> {
        self.run(env, |client, now| client.emoji_tone(tone, now))
    }

    pub fn pick_emoji(self: &Rc<Self>, env: &mut Env, emoji: &str) -> Result<()> {
        self.run(env, |client, now| client.pick_emoji(emoji, now))
    }

    pub fn search(self: &Rc<Self>, env: &mut Env, words: &str) -> Result<()> {
        self.run(env, |client, now| client.search(words, now))
    }

    pub fn act(self: &Rc<Self>, env: &mut Env, action: &Action, typed: &Typed) -> Result<()> {
        self.run(env, |client, now| client.act(action, typed, now))
    }

    /// The network or a store has something to say, or the timer is over.
    pub fn news(self: &Rc<Self>, env: &mut Env) -> Result<()> {
        let stored = self.stores.borrow().events();
        let files = self.files.events();
        let left = self.past.as_ref().and_then(Disk::found);
        let left_behind = self.past.as_ref().and_then(Disk::left_behind);
        // Whatever still has to wait sets it again.
        self.timer.at.set(None);
        self.beat.at.set(None);
        let can_play = play::take_ready(env, self);
        let heard = notices::take();
        let mut has_more = false;
        self.run(env, |client, now| {
            let mut todo = Vec::new();
            for heard in heard {
                match heard {
                    Heard::Address(token) => {
                        let address = token.map(|token| PushTarget::Android { token });
                        todo.extend(client.reachable_at(address, now));
                    }
                    Heard::Distributor(said) => {
                        todo.extend(client.distributor_said(said, now));
                    }
                    Heard::Declined(id, place, done) => {
                        self.declines.borrow_mut().push(done);
                        todo.extend(client.declined(&id, place, now));
                    }
                    Heard::Push { push, done } => {
                        let wake = push.wake.and_then(Id::new);
                        self.pushes.borrow_mut().push((wake.clone(), done));
                        let kind = push.kind.as_deref();
                        todo.extend(client.pushed(&push.server, wake, kind, now));
                    }
                }
            }
            let (own, more) = client.hear_some(|most| self.net.some_events(most), now);
            todo.extend(own);
            has_more = more;
            for event in stored {
                todo.extend(client.stored(event, now));
            }
            if let Some(left) = left {
                todo.extend(client.found_past(left.past, now));
                let (more, is_done) = client.choices_from_1x(left.choices.as_deref(), now);
                todo.extend(more);
                if let Some(past) = self.past.as_ref().filter(|_| is_done) {
                    past.took_choices();
                }
            }
            if !can_play {
                client.cannot_play();
            }
            if let Some(words) = left_behind {
                client.say_left_behind(words);
            }
            if let Some((past, users)) = self.past.as_ref().zip(client.signed_in()) {
                past.signed_in(users);
            }
            for done in files {
                match done {
                    Done::Shown(account, load, picture) => {
                        self.pictures.borrow_mut().done(account, load, picture);
                    }
                    Done::Saved(saved) => {
                        client.saved(saved.account, &saved.what, SAVED);
                        self.saved.replace(Some(saved));
                    }
                    done => todo.extend(tell(client, done, now)),
                }
            }
            todo.extend(client.tick(now));
            todo
        })?;
        if has_more {
            self.timer.come_back(env)?;
        }
        Ok(())
    }

    /// Android's player has given up in the middle.
    pub fn cannot_play(self: &Rc<Self>, env: &mut Env) -> Result<()> {
        self.run(env, |client, _| {
            client.cannot_play();
            vec![]
        })
    }

    /// What a player gets now, and whether it may play.
    pub fn track(&self) -> (Option<Track>, bool) {
        let client = self.client.borrow();
        (client.track().cloned(), client.may_play())
    }

    pub fn network(self: &Rc<Self>, env: &mut Env, there: bool) -> Result<()> {
        // Another one can cost something else.
        self.asked.set(None);
        if there {
            self.pictures.borrow_mut().try_again();
        }
        self.run(env, |client, now| client.network(there, now))
    }

    pub fn shown(self: &Rc<Self>, env: &mut Env, shown: bool) -> Result<()> {
        if shown {
            // An activity that takes over has it by now. For the one that was there all the
            // time, it would be old when someone opens the same page again.
            drop(self.field.take());
        }
        self.asked.set(None);
        if let Some(past) = self.past.as_ref().filter(|_| shown) {
            past.look();
        }
        self.run(env, |client, now| client.shown(shown, now))?;
        if !shown {
            // Android can end the app as soon as this returns, and says nothing before it does. What
            // somebody has just written only takes a moment, also if older words have to be read
            // first.
            let end = Instant::now() + LAST_WORDS;
            while self.stores.borrow().settle(end) {
                self.news(env)?;
            }
            return Ok(());
        }
        // All of these can be others since someone last looked.
        let (name, region) = (notices::zone_name(env)?, notices::region(env)?);
        self.run(env, |client, now| {
            client.use_zone(name, notices::offset);
            client.use_region(&region);
            client.zone(notices::zone(unix()), now)
        })?;
        notices::hide_unknown(env, &self.context)?;
        self.look_at_permission(env)?;
        // Android can only ask while the app is in front, so the question may have waited.
        let waits = self.call().is_some_and(|call| call.wants_microphone);
        match self.newest() {
            Some(window) if waits => call::ask_for_microphone(env, self, &window.host.activity),
            _ => Ok(()),
        }
    }

    /// Whether Android lets the app show notices.
    pub fn look_at_permission(self: &Rc<Self>, env: &mut Env) -> Result<()> {
        let allowed = notices::allowed(env, &self.context, &self.notices)?;
        // Somebody may have installed something for it, or removed it.
        let wakers = wakers(env, &self.context);
        self.run(env, |client, now| {
            let mut todo = Vec::new();
            if let Some(wakers) = wakers {
                todo.extend(client.can_be_woken_by(wakers, now));
            }
            todo.extend(client.allowed(allowed, now));
            todo
        })
    }

    /// Where Google finds this phone, or nothing if it couldn't say.
    pub fn found(self: &Rc<Self>, env: &mut Env, token: Option<String>) -> Result<()> {
        let address = token.map(|token| PushTarget::Android { token });
        self.run(env, |client, now| client.reachable_at(address, now))
    }

    /// Someone touched a notice.
    pub fn touched(self: &Rc<Self>, env: &mut Env, touch: Touch) -> Result<()> {
        self.run(env, |client, now| match touch {
            Touch::Notice(id, place) => client.tapped(&id, place, now),
            Touch::Answer(id, place) => client.answered(&id, place, now),
            Touch::Push(server, wake) => client.tapped_push(&server, wake, now),
        })
    }

    /// Everything about this push is done.
    pub fn woke(&self, wake: Option<&Id>) {
        self.pushes.borrow_mut().retain(|(own, done)| {
            let waits = own.as_ref() != wake;
            if !waits {
                // Google's thread may have given up.
                let _ = done.send(());
            }
            waits
        });
    }

    pub fn context(&self) -> &Context<'static> {
        &self.context
    }

    pub fn reminders(&self) -> &Reminders {
        &self.reminders
    }

    pub fn notice_files(&self) -> &notices::Files {
        &self.notices
    }

    /// The activity that someone looks at, if there is one.
    pub fn activity(&self) -> Option<Rc<Host>> {
        self.newest().map(|window| window.host.clone())
    }

    /// The system opened an activity with this address.
    pub fn returned(self: &Rc<Self>, env: &mut Env, address: String) -> Result<()> {
        self.run(env, |client, now| client.returned(address, now))
    }

    pub fn open(self: &Rc<Self>, env: &mut Env, host: Rc<Host>) -> Result<()> {
        // Android makes a new one for the small window too, if that has another shape.
        let is_small = small::is_in(env, &host.activity);
        self.windows.borrow_mut().push(Rc::new(Window {
            host,
            shape: RefCell::new(None),
            card: ui::Card::default(),
            guard: Rc::default(),
            page: RefCell::new(None),
            is_small: Cell::new(is_small),
            was_small: Cell::new(is_small),
            told: small::Told::default(),
            hiding: hiding::Told::default(),
        }));
        self.draw(env)?;
        self.follow_ring(env)?;
        self.load_pictures(env)
    }

    fn window(&self, id: jlong) -> Option<Rc<Window>> {
        let windows = self.windows.borrow();
        let window = windows.iter().find(|window| window.host.id == id)?;
        Some(window.clone())
    }

    /// Whether nobody may get this touch, because it was for something that has just gone.
    pub fn keeps(self: &Rc<Self>, env: &mut Env, id: jlong, touch: &MotionEvent) -> Result<bool> {
        let Some(window) = self.window(id) else {
            return Ok(false);
        };
        let is_kept = window.guard.keeps(env, &window.host, touch)?;
        if !is_kept {
            ui::call::touched(env, self, touch)?;
        }
        if window.guard.takes_covered() {
            // Nobody should tap in vain, and there are screens without a line for this.
            toast(env, window.host.activity.as_ref(), COVERED)?;
        }
        Ok(is_kept)
    }

    /// This activity is the small window now, or isn't any more.
    pub fn small(self: &Rc<Self>, env: &mut Env, id: jlong, is_small: bool) -> Result<()> {
        match self.window(id) {
            Some(window) if window.is_small.replace(is_small) != is_small => self.draw(env),
            _ => Ok(()),
        }
    }

    /// Somebody sees this activity again, or for the first time.
    pub fn is_seen(&self, env: &mut Env, id: jlong) {
        if let Some(window) = self.window(id) {
            window.hiding.comes(env, &window.host.activity);
        }
    }

    /// Something else is in front of this activity.
    pub fn pauses(&self, env: &mut Env, id: jlong) {
        if let Some(window) = self.window(id) {
            let hides = self.client.borrow().hides_itself();
            window.hiding.leaves(env, &window.host.activity, hides);
        }
    }

    /// Nothing of this activity is on the screen any more.
    pub fn stops(&self, env: &mut Env, id: jlong) {
        if let Some(window) = self.window(id) {
            let hides = self.client.borrow().hides_itself();
            window.hiding.stops(env, &window.host.activity, hides);
        }
    }

    /// Someone goes to another app.
    pub fn leaves(&self, env: &mut Env, id: jlong) {
        if let Some(window) = self.window(id).filter(|_| !call::is_asking()) {
            window.told.leaves(env, &window.host.activity);
        }
    }

    pub fn host(&self, id: jlong) -> Option<Rc<Host>> {
        let windows = self.windows.borrow();
        let window = windows.iter().find(|window| window.host.id == id)?;
        Some(window.host.clone())
    }

    /// For an activity that ends.
    pub fn close(&self, env: &mut Env, id: jlong) -> Result<()> {
        let Some(host) = self.host(id) else {
            return Ok(());
        };
        let ended = host.end(env);
        // Even if that failed. Dropping it releases every reference to the activity.
        self.windows
            .borrow_mut()
            .retain(|window| window.host.id != id);
        ended
    }

    /// Numbers for `adb shell dumpsys activity`.
    pub fn report(&self) -> impl Iterator<Item = (&'static str, u64)> {
        let own = self.client.borrow().report();
        own.into_iter().chain(net::report()).chain(call::report())
    }
}

/// Whether it says where the list of a room goes, or its field.
fn is_move(hint: &Hint) -> bool {
    matches!(
        hint,
        Hint::Show(..) | Hint::End(_) | Hint::Write(_) | Hint::Ask(..)
    )
}

/// Something happened to a file.
fn tell(client: &mut Client, done: Done, now: Now) -> Vec<Do> {
    match done {
        Done::Fetching(account, file, fetched) => client.fetching(account, file, fetched),
        Done::Picked(account, file, picked) => return client.picked(account, file, picked, now),
        Done::Asks(account, file, picked) => client.ask_about(account, file, picked),
        Done::Lost(account, file, lost) => return client.lost(account, file, lost, now),
        Done::Read(account, read, bytes) => return client.read(account, &read, bytes, now),
        Done::Wrote(account, load) => return client.wrote(account, load, now),
        Done::Track(account, load, what) => {
            return client.loaded_track(account, load, what, now);
        }
        Done::Holds(account, load, can_clean) => {
            return client.ask_before_handing(account, load, can_clean, now);
        }
        Done::Copied(account, what) => return client.copied(account, what, now),
        Done::Portrait(account, picture) => return client.portrait(account, picture, now),
        Done::Unsaved(account, load, why) => {
            let todo = client.stop(account, load, now);
            client.inform(&why);
            return todo;
        }
        // Whoever has the pictures and the saved file takes these.
        Done::Shown(..) | Done::Saved(_) => {}
    }
    Vec::new()
}

/// The files that another app names. Some camera apps name the photo that they were asked for,
/// which isn't another app's.
fn named(env: &mut Env, context: &Context, intent: &Intent) -> Result<Vec<Held>> {
    let own = photo_authority(env, context)?;
    let mut all = Vec::new();
    let several = intent.get_clip_data(env)?;
    if several.is_null() {
        all.push(intent.get_data(env)?);
    } else {
        for at in 0..several.get_item_count(env)? {
            all.push(several.get_item_at(env, at)?.get_uri(env)?);
        }
    }
    let mut found = Vec::new();
    for one in all {
        if one.is_null() {
            continue;
        }
        let authority = one.get_authority(env)?;
        if authority.is_null() || authority.try_to_string(env)? != own {
            found.push(Held::App(env.new_global_ref(&one)?));
        }
    }
    Ok(found)
}

/// The files that somebody pasted or dropped. Nothing if there are words too, as when someone
/// copies from a page, because then those are meant. The address of a page is words as well.
pub fn pasted(env: &mut Env, clip: &ClipData, leave: &JObject) -> Result<Option<Vec<Held>>> {
    let mut found = Vec::new();
    for at in 0..clip.get_item_count(env)? {
        let item = clip.get_item_at(env, at)?;
        let words = item.get_text(env)?;
        if !words.is_null() && !to_string(env, &words)?.trim().is_empty() {
            return Ok(None);
        }
        let address = item.get_uri(env)?;
        if address.is_null() {
            return Ok(None);
        }
        let scheme = address.get_scheme(env)?;
        if scheme.is_null() || scheme.try_to_string(env)? != "content" {
            return Ok(None);
        }
        let address = env.new_global_ref(&address)?;
        found.push(if leave.is_null() {
            Held::App(address)
        } else {
            Held::Lent {
                address,
                _leave: env.new_global_ref(leave)?,
            }
        });
    }
    Ok(Some(found).filter(|found| !found.is_empty()))
}

/// What the manifest calls the folder for photos.
fn photo_authority(env: &mut Env, context: &Context) -> Result<String> {
    let package = context.get_package_name(env)?.try_to_string(env)?;
    Ok(format!("{package}.photos"))
}

/// Offers the phone's own app for picking files, and beside it the camera if there is a place
/// for a `photo`. Neither needs a permission. This app can read only what someone picks, and
/// the camera app can write only this one file.
fn pick(env: &mut Env, activity: &Activity, photo: Option<&Path>, several: bool) -> Result<()> {
    let action = env.new_string(ACTION_OPEN_DOCUMENT)?;
    let category = env.new_string(CATEGORY_OPENABLE)?;
    let multiple = env.new_string(EXTRA_ALLOW_MULTIPLE)?;
    let any = env.new_string("*/*")?;
    let files = Intent::new(env)?
        .set_action(env, &action)?
        .add_category(env, &category)?
        .put_flag(env, &multiple, several)?
        .set_type(env, &any)?;
    let camera = photo.map(|photo| camera(env, activity.as_ref(), photo));
    let intent = if let Some(Ok(camera)) = camera {
        let title = env.new_string("Add files")?;
        let more = env.new_string(EXTRA_INITIAL_INTENTS)?;
        let cameras = JObjectArray::<Parcelable>::new(env, 1, &camera)?;
        Intent::create_chooser(env, &files, &title)?.put_items(env, &more, &cameras)?
    } else {
        env.exception_clear();
        files
    };
    activity.start_activity_for_result(env, &intent, PICK)
}

/// The same for one picture, without the camera.
fn pick_picture(env: &mut Env, activity: &Activity) -> Result<()> {
    let action = env.new_string(ACTION_OPEN_DOCUMENT)?;
    let category = env.new_string(CATEGORY_OPENABLE)?;
    let pictures = env.new_string("image/*")?;
    let intent = Intent::new(env)?
        .set_action(env, &action)?
        .add_category(env, &category)?
        .set_type(env, &pictures)?;
    activity.start_activity_for_result(env, &intent, PICK_PORTRAIT)
}

/// `FileProvider` in the manifest knows the folder under this name.
fn camera<'local>(
    env: &mut Env<'local>,
    context: &Context,
    photo: &Path,
) -> Result<Intent<'local>> {
    // Values of `Intent`: the other app may read and write the address that comes along.
    const GRANTS: jint = 0x1 | 0x2;
    let missing = || Error::NullPtr("a place for a photo");
    let name = photo.file_name().and_then(OsStr::to_str);
    let name = name.ok_or_else(missing)?;
    fs::create_dir_all(photo.parent().ok_or_else(missing)?).map_err(|_| missing())?;
    let authority = photo_authority(env, context)?;
    let address = env.new_string(format!("content://{authority}/photos/{name}"))?;
    let address = Uri::parse(env, &address)?;
    let action = env.new_string(ACTION_IMAGE_CAPTURE)?;
    let output = env.new_string(EXTRA_OUTPUT)?;
    let label = env.new_string("Photo")?;
    // The grant is for whatever is in the clip.
    let clip = ClipData::new_raw_uri(env, &label, &address)?;
    let intent = Intent::new(env)?
        .set_action(env, &action)?
        .put_item(env, &output, &address)?
        .add_flags(env, GRANTS)?;
    intent.set_clip_data(env, &clip)?;
    Ok(intent)
}

fn limits(env: &mut Env, context: &Context) -> Result<(bool, bool)> {
    let name = env.new_string(CONNECTIVITY_SERVICE)?;
    let network = context.get_system_service(env, &name)?;
    let network = env.cast_local::<ConnectivityManager>(network)?;
    let name = env.new_string(POWER_SERVICE)?;
    let power = context.get_system_service(env, &name)?;
    let power = env.cast_local::<PowerManager>(power)?;
    Ok((
        network.is_active_network_metered(env)?,
        power.is_power_save_mode(env)?,
    ))
}

/// Copies a text, and says what came of it.
fn copied(env: &mut Env, context: &Context, text: &str, is_secret: bool) -> &'static str {
    if ui::set_clipboard(env, context, text, is_secret).is_ok() {
        return COPIED;
    }
    env.exception_clear();
    NOT_COPIED
}

/// Hands a text to the system, for an app that someone chooses.
fn share(env: &mut Env, context: &Context, text: &str) -> Result<()> {
    let text = env.new_string(text)?;
    let (action, kind) = (env.new_string(ACTION_SEND)?, env.new_string("text/plain")?);
    let name = env.new_string(EXTRA_TEXT)?;
    let intent = Intent::new(env)?
        .set_action(env, &action)?
        .set_type(env, &kind)?
        .put_text(env, &name, &text)?;
    let chooser = Intent::create_chooser(env, &intent, JCharSequence::null())?;
    context.start_activity(env, &chooser)
}

/// Lets another app show a file in Downloads. It may read this one and nothing else.
fn open_saved(env: &mut Env, context: &Context, saved: &Saved) -> Result<()> {
    // The value of `Intent.FLAG_GRANT_READ_URI_PERMISSION`.
    const READS: jint = 0x1;
    let action = env.new_string(ACTION_VIEW)?;
    // What the server found in it, and not what the sender said.
    let kind = env.new_string(saved.mime.as_deref().unwrap_or("*/*"))?;
    let at: &Uri = &saved.at;
    let intent = Intent::new(env)?
        .set_action(env, &action)?
        .set_data_and_type(env, at, &kind)?
        .add_flags(env, READS)?;
    context.start_activity(env, &intent)
}

/// Opens a web page or a mail, and nothing else: any other scheme is the way into some app. Says
/// whether it did.
fn open_page(env: &mut Env, context: &Context, page: &str) -> bool {
    if !is_link(page) {
        return false;
    }
    let is_open = open_address(env, context, page).is_ok();
    if !is_open {
        env.exception_clear();
    }
    is_open
}

/// Opens it in whichever app takes it. Check the address first.
fn open_address(env: &mut Env, context: &Context, page: &str) -> Result<()> {
    let page = env.new_string(page)?;
    let address = Uri::parse(env, &page)?;
    let action = env.new_string(ACTION_VIEW)?;
    let category = env.new_string(CATEGORY_BROWSABLE)?;
    let intent = Intent::new(env)?
        .set_action(env, &action)?
        .add_category(env, &category)?
        .set_data(env, &address)?;
    context.start_activity(env, &intent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_that_can_not_be_read_are_not_the_same_as_none() {
        let folder = std::env::temp_dir().join(format!("aulora-calls-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("calls");
        assert_eq!(kept_text(&file), None);
        net::replace(&file, b"{}").unwrap();
        assert_eq!(kept_text(&file).as_deref(), Some("{}"));
        // Not text any more.
        net::replace(&file, &[0xff, 0xfe]).unwrap();
        assert_eq!(kept_text(&file).as_deref(), Some(""));
        fs::remove_dir_all(folder).unwrap();
    }
}
