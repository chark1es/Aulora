//! The app while its process lives, on Android's main thread. It passes what happened to
//! the client of `aulora-screens`, carries out what that decides, and draws what it
//! describes. Activities come and go, and rotation needs nothing kept, because all of it is
//! here.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    time::{SystemTime, UNIX_EPOCH},
};

use aulora_account::{Chance, Do, Now, thread::Net};
use aulora_api::identity::Device;
use aulora_screens::{
    Client,
    chat::{Board, Hint, Room, Said},
    stores::Stores,
    view::{Action, Kind, Shape, Spot, Typed, View as Described},
};
use aulora_ui_android::{Host, widgets::say};
use jni::{
    Env,
    errors::Result,
    refs::Global,
    sys::{jint, jlong},
};

use crate::{
    android::*,
    net::{self, PhoneKeys},
    ui,
};

/// The version that a server's minimum is compared with.
pub const VERSION: &str = "2.0.0";

const AUTHORITY: &str = "This phone doesn’t know who issued the server’s certificate, so nothing \
    was sent. If your organization has its own certificate authority, install its certificate in \
    Android’s security settings, then try again.";

// Values of public constants in the Android SDK.
const CONNECTIVITY_SERVICE: &str = "connectivity";
const POWER_SERVICE: &str = "power";
const ACTION_VIEW: &str = "android.intent.action.VIEW";
const CATEGORY_BROWSABLE: &str = "android.intent.category.BROWSABLE";

const COPIED: &str = "Copied";
const NOT_COPIED: &str = "Couldn’t copy the text";
const NO_BROWSER: &str = "No app on this phone opens that link";

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

pub struct App {
    client: RefCell<Client>,
    net: Net,
    /// Nothing here waits for them. They have threads of their own.
    stores: RefCell<Stores<PhoneKeys>>,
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
    /// Where the list of messages has to go.
    moves: RefCell<Vec<Hint>>,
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
}

impl Timer {
    fn new(env: &mut Env) -> Result<Self> {
        let looper = Looper::get_main_looper(env)?;
        let handler = Handler::new(env, &looper)?;
        let notice = NetNotice::new(env, 0, 0)?;
        Ok(Self {
            handler: env.new_global_ref(&handler)?,
            notice: env.new_global_ref(&notice)?,
            at: Cell::new(None),
        })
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
}

fn random<const N: usize>() -> Option<[u8; N]> {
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
    let unix = SystemTime::now().duration_since(UNIX_EPOCH);
    Ok(Now {
        ticks: SystemClock::elapsed_realtime(env)?.cast_unsigned(),
        unix: unix.map_or(0, |since| since.as_millis() as i64),
    })
}

/// The app, if it has started.
pub fn running() -> Option<Rc<App>> {
    APP.with_borrow(Clone::clone)
}

/// The app, which starts with its first activity.
pub fn start(env: &mut Env, activity: &Activity) -> Result<Rc<App>> {
    if let Some(app) = running() {
        return Ok(app);
    }
    let context: &Context = activity.as_ref();
    let folder = private_folder(env, context);
    let net = net::start(env, folder.as_deref())?;
    let stores = net::stores(env, folder.as_deref())?;
    let device = Device {
        // Such as "Pixel 8". People see it in the list of their sessions.
        name: Build::model(env)?.try_to_string(env)?,
        platform: "android".into(),
    };
    let (client, first) = Client::new(device, CHANCE, AUTHORITY);
    let app = Rc::new(App {
        client: RefCell::new(client),
        net,
        stores: RefCell::new(stores),
        timer: Timer::new(env)?,
        writing: RefCell::new(None),
        moves: RefCell::default(),
        windows: RefCell::default(),
        view: RefCell::new(None),
        asked: Cell::new(None),
        cursor: Cell::new(None),
        _network: listen(env, context),
    });
    APP.set(Some(app.clone()));
    app.carry_out(env, first)?;
    Ok(app)
}

/// Left out of backups and device transfers. The app works without it, and then forgets
/// its sign-ins.
fn private_folder(env: &mut Env, context: &Context) -> Option<PathBuf> {
    let path = context
        .get_no_backup_files_dir(env)
        .and_then(|folder| folder.get_absolute_path(env))
        .and_then(|path| path.try_to_string(env));
    if path.is_err() {
        env.exception_clear();
    }
    path.ok().map(PathBuf::from)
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
        self.draw(env)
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
        for one in todo {
            match one {
                Do::Browse(page) => self.browse(env, &page),
                order => self.net.order(order),
            }
        }
        let (errands, wake) = {
            let mut client = self.client.borrow_mut();
            (client.errands(), client.wake())
        };
        for errand in errands {
            self.stores.borrow_mut().carry_out(errand);
        }
        self.timer.set(env, wake)
    }

    /// Opens the page in whatever browser the person uses, never in a view of the app.
    fn browse(&self, env: &mut Env, page: &str) {
        let Some(window) = self.newest() else {
            return;
        };
        if open_page(env, window.host.activity.as_ref(), page).is_err() {
            env.exception_clear();
            let todo = self.client.borrow_mut().no_browser();
            for one in todo {
                self.net.order(one);
            }
        }
    }

    fn newest(&self) -> Option<Rc<Window>> {
        self.windows.borrow().last().cloned()
    }

    fn draw(self: &Rc<Self>, env: &mut Env) -> Result<()> {
        let view = self.client.borrow_mut().view();
        self.view.replace(view.clone());
        // Until the sign-ins are here, Android's launch window stays.
        let (Some(view), Some(window)) = (view, self.newest()) else {
            return Ok(());
        };
        let hints = self.client.borrow_mut().hints();
        let mut after = Vec::new();
        for hint in hints {
            match hint {
                Hint::Say(_) | Hint::Copy(_) | Hint::Open(_) => after.push(hint),
                to => self.moves.borrow_mut().push(to),
            }
        }
        let same = window.shape.borrow().as_ref() == Some(&view.shape);
        if same {
            window.host.refresh(env)?;
        } else {
            window.shape.replace(Some(view.shape.clone()));
            ui::show(env, &window.host, self, &view)?;
        }
        let activity = &window.host.activity;
        for hint in after {
            let text = match hint {
                Hint::Copy(text) if ui::set_clipboard(env, activity.as_ref(), &text).is_ok() => {
                    COPIED.to_owned()
                }
                Hint::Copy(_) => {
                    env.exception_clear();
                    NOT_COPIED.to_owned()
                }
                Hint::Open(address) => {
                    if open_page(env, activity.as_ref(), &address).is_ok() {
                        continue;
                    }
                    env.exception_clear();
                    NO_BROWSER.to_owned()
                }
                Hint::Say(text) => text,
                _ => continue,
            };
            let view = activity.get_window(env)?.get_decor_view(env)?;
            say(env, &view, &text)?;
        }
        Ok(())
    }

    /// Where the list of this room has to go now.
    pub fn moves(&self, room: &Room) -> Vec<Hint> {
        let mut all = self.moves.take();
        all.retain(|hint| {
            matches!(hint, Hint::Show(own, _) | Hint::End(own) | Hint::Write(own) if own == room)
        });
        all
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

    pub fn search(self: &Rc<Self>, env: &mut Env, words: &str) -> Result<()> {
        self.run(env, |client, now| client.search(words, now))
    }

    pub fn act(self: &Rc<Self>, env: &mut Env, action: &Action, typed: &Typed) -> Result<()> {
        self.run(env, |client, now| client.act(action, typed, now))
    }

    /// The network or a store has something to say, or the timer is over.
    pub fn news(self: &Rc<Self>, env: &mut Env) -> Result<()> {
        let (events, stored) = (self.net.events(), self.stores.borrow().events());
        // Whatever still has to wait sets it again.
        self.timer.at.set(None);
        self.run(env, |client, now| {
            let mut todo = Vec::new();
            for event in events {
                todo.extend(client.handle(event, now));
            }
            for event in stored {
                todo.extend(client.stored(event, now));
            }
            todo.extend(client.tick(now));
            todo
        })
    }

    pub fn network(self: &Rc<Self>, env: &mut Env, there: bool) -> Result<()> {
        // Another one can cost something else.
        self.asked.set(None);
        self.run(env, |client, now| client.network(there, now))
    }

    pub fn shown(self: &Rc<Self>, env: &mut Env, shown: bool) -> Result<()> {
        self.asked.set(None);
        self.run(env, |client, now| client.shown(shown, now))
    }

    /// The system opened an activity with this address.
    pub fn returned(self: &Rc<Self>, env: &mut Env, address: String) -> Result<()> {
        self.run(env, |client, now| client.returned(address, now))
    }

    pub fn open(self: &Rc<Self>, env: &mut Env, host: Rc<Host>) -> Result<()> {
        self.windows.borrow_mut().push(Rc::new(Window {
            host,
            shape: RefCell::new(None),
        }));
        self.draw(env)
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
        own.into_iter().chain(net::report())
    }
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

fn open_page(env: &mut Env, context: &Context, page: &str) -> Result<()> {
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
