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
    view::{Action, Kind, Shape, Spot, Typed, View as Described},
};
use aulora_ui_android::Host;
use jni::{
    Env,
    errors::Result,
    refs::Global,
    sys::{jint, jlong},
};

use crate::{android::*, net, ui};

/// The version that a server's minimum is compared with.
pub const VERSION: &str = "2.0.0";

const AUTHORITY: &str = "This phone doesn’t know who issued the server’s certificate, so nothing \
    was sent. If your organization has its own certificate authority, install its certificate in \
    Android’s security settings, then try again.";

// Values of public constants in the Android SDK.
const CONNECTIVITY_SERVICE: &str = "connectivity";
const ACTION_VIEW: &str = "android.intent.action.VIEW";
const CATEGORY_BROWSABLE: &str = "android.intent.category.BROWSABLE";

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

pub struct App {
    client: RefCell<Client>,
    net: Net,
    /// One for each activity that is there. A replacement can start before the old one
    /// ends.
    windows: RefCell<Vec<Rc<Window>>>,
    /// What the client described last.
    view: RefCell<Option<Described>>,
    /// Where someone was typing, for an activity that takes over.
    cursor: Cell<Option<Cursor>>,
    /// Tells about the network for as long as the process lives.
    _network: Option<Global<NetworkListener<'static>>>,
}

/// The field, the selection in it, and whether the keyboard was open.
type Cursor = (Kind, (jint, jint), bool);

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
    let device = Device {
        // Such as "Pixel 8". People see it in the list of their sessions.
        name: Build::model(env)?.try_to_string(env)?,
        platform: "android".into(),
    };
    let (client, first) = Client::new(device, CHANCE, AUTHORITY);
    let app = Rc::new(App {
        client: RefCell::new(client),
        net,
        windows: RefCell::default(),
        view: RefCell::new(None),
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
        let todo = decide(&mut self.client.borrow_mut(), now);
        self.carry_out(env, todo)?;
        self.draw(env)
    }

    fn carry_out(&self, env: &mut Env, todo: Vec<Do>) -> Result<()> {
        for one in todo {
            match one {
                Do::Browse(page) => self.browse(env, &page),
                order => self.net.order(order),
            }
        }
        Ok(())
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
        let same = window.shape.borrow().as_ref() == Some(&view.shape);
        if same {
            return window.host.refresh(env);
        }
        window.shape.replace(Some(view.shape.clone()));
        ui::show(env, &window.host, self, &view)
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

    pub fn act(self: &Rc<Self>, env: &mut Env, action: &Action, typed: &Typed) -> Result<()> {
        self.run(env, |client, now| client.act(action, typed, now))
    }

    /// The network thread has something to say.
    pub fn news(self: &Rc<Self>, env: &mut Env) -> Result<()> {
        let events = self.net.events();
        self.run(env, |client, now| {
            let mut todo = Vec::new();
            for event in events {
                todo.extend(client.handle(event, now));
            }
            todo
        })
    }

    pub fn network(self: &Rc<Self>, env: &mut Env, there: bool) -> Result<()> {
        self.run(env, |client, now| client.network(there, now))
    }

    pub fn shown(self: &Rc<Self>, env: &mut Env, shown: bool) -> Result<()> {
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
