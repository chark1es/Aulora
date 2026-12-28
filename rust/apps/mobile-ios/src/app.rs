//! The app while its process lives, on the main thread. It passes what happened to the
//! client of `aulora-screens`, carries out what that decides, and has the scene draw what it
//! describes. iOS can take the window away and give another one, and nothing is lost,
//! because all of it is here.
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use aulora_account::{Chance, Do, Now, thread::Net};
use aulora_api::identity::Device;
use aulora_screens::{
    Client, Place,
    view::{Action, Kind, Typed},
};
use aulora_ui_uikit::{saved::File, turn};
use objc2::{ClassType, MainThreadMarker};
use objc2_foundation::{
    NSSearchPathDirectory, NSSearchPathDomainMask, NSSearchPathForDirectoriesInDomains, NSString,
};
use objc2_ui_kit::{UIApplication, UIDevice, UIWindowScene};

use crate::scene::{self, Window};
use crate::{keychain::Keychain, network::Network, trust::AppleTrust, vault::Vault, visit::Visit};

/// The version that a server's minimum is compared with.
pub const VERSION: &str = "2.0.0";

const AUTHORITY: &str = "This phone doesn’t know who issued the server’s certificate, so nothing \
    was sent. If your organization has its own certificate authority, install its profile in \
    Settings, turn it on under General, About, Certificate Trust Settings, then try again.";

thread_local! {
    static APP: RefCell<Option<Rc<App>>> = const { RefCell::new(None) };
}

pub struct App {
    /// Never borrowed across a call to UIKit.
    client: RefCell<Client>,
    net: Net,
    window: RefCell<Option<Rc<Window>>>,
    /// The sheet for signing in with a provider, with its number.
    visit: RefCell<Option<(u64, Visit)>>,
    visits: Cell<u64>,
    /// Where someone is, for the next run, and what the file has of it.
    file: File,
    written: RefCell<Option<Place>>,
    /// Tells about the network for as long as the process lives.
    _network: Option<Network>,
}

pub fn main() {
    let mtm = MainThreadMarker::new().expect("main runs on the main thread");
    // Info.plist names the scene's delegate, so the class has to be there before UIKit
    // looks it up.
    scene::register();
    let delegate = NSString::from_class(scene::AppDelegate::class());
    UIApplication::main(None, Some(&delegate), mtm);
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

/// Milliseconds that go on while the phone sleeps. `Instant` stands still then.
fn ticks() -> u64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: a clock that every iOS has, and a valid place for the answer.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut time) };
    time.tv_sec as u64 * 1000 + time.tv_nsec as u64 / 1_000_000
}

fn now() -> Now {
    let unix = SystemTime::now().duration_since(UNIX_EPOCH);
    Now {
        ticks: ticks(),
        unix: unix.map_or(0, |since| since.as_millis() as i64),
    }
}

/// iOS deletes this folder with the app, which the vault relies on.
fn own_folder() -> PathBuf {
    let folders = NSSearchPathForDirectoriesInDomains(
        NSSearchPathDirectory::ApplicationSupportDirectory,
        NSSearchPathDomainMask::UserDomainMask,
        true,
    );
    let folder = folders.firstObject().map(|path| path.to_string());
    folder.map_or_else(std::env::temp_dir, PathBuf::from)
}

/// The app, if it has started.
pub fn running() -> Option<Rc<App>> {
    APP.with_borrow(Clone::clone)
}

/// The app, which starts with its first window.
pub fn start(mtm: MainThreadMarker) -> Rc<App> {
    if let Some(app) = running() {
        return app;
    }
    let folder = own_folder();
    let mark = folder.join("signed-in");
    let net = Net::start(
        VERSION,
        format!("Aulora/{VERSION} (iOS)"),
        move || Vault::new(Keychain, mark),
        AppleTrust::new,
        || {
            turn::wake(news);
            true
        },
    )
    // Without this thread the app can do nothing, so a crash that iOS reports is better.
    .expect("the network's thread starts");
    let device = Device {
        // iOS only tells the kind of device. People see it in the list of their sessions.
        name: UIDevice::currentDevice(mtm).model().to_string(),
        platform: "ios".into(),
    };
    let (mut client, first) = Client::new(device, CHANCE, AUTHORITY);
    let file = File::new(folder.join("open"));
    if let Some(place) = file.read() {
        client.resume(place);
    }
    let app = Rc::new(App {
        client: RefCell::new(client),
        net,
        window: RefCell::new(None),
        visit: RefCell::new(None),
        visits: Cell::new(0),
        file,
        written: RefCell::new(None),
        _network: Network::watch(network),
    });
    APP.set(Some(app.clone()));
    app.carry_out(first);
    app
}

/// The network's thread has something to say.
fn news() {
    let Some(app) = running() else { return };
    let events = app.net.events();
    app.run(|client, now| {
        let mut todo = Vec::new();
        for event in events {
            todo.extend(client.handle(event, now));
        }
        todo
    });
}

/// The network came, went, or is another one.
fn network(there: bool) {
    if let Some(app) = running() {
        app.run(|client, now| client.network(there, now));
    }
}

/// Draws again what couldn't be drawn during a transition.
pub fn draw() {
    if let Some(app) = running() {
        app.draw();
    }
}

/// UIKit went back by itself.
pub fn settled(workspace: u64, screens: usize) {
    if let Some(app) = running() {
        app.run(|client, _| {
            client.settle(workspace, screens);
            Vec::new()
        });
    }
}

/// Someone tapped something. `typed` is what the fields of its form hold.
pub fn act(action: &Action, typed: &Typed) {
    if let Some(app) = running() {
        // Whoever can tap doesn't look at the sheet any more.
        app.end_visit();
        app.run(|client, now| client.act(action, typed, now));
    }
}

/// What was typed before, for a field that may show it again.
pub fn typed(kind: Kind) -> String {
    let app = running();
    app.map_or_else(String::new, |app| app.client.borrow().typed(kind).into())
}

/// The sheet of a visit has closed, with the address that it ended at if someone got so far.
fn visited(number: u64, address: Option<String>) {
    let Some(app) = running() else { return };
    let current = app.visit.borrow().as_ref().map(|(own, _)| *own);
    // It can belong to an earlier attempt, and then says nothing about this one.
    if current != Some(number) {
        return;
    }
    let ended = app.visit.take();
    app.run(|client, now| match address {
        Some(address) => client.returned(address, now),
        None => client.act(&Action::Back, &Typed::default(), now),
    });
    drop(ended);
}

impl App {
    /// Lets the client decide, does what it says, and draws the outcome.
    fn run(&self, decide: impl FnOnce(&mut Client, Now) -> Vec<Do>) {
        let todo = decide(&mut self.client.borrow_mut(), now());
        self.carry_out(todo);
        self.draw();
        self.write_place();
    }

    /// iOS can end the app at any time and doesn't say so.
    fn write_place(&self) {
        let place = self.client.borrow().place();
        if place.is_none() || *self.written.borrow() == place {
            return;
        }
        // If it fails, the next run begins at the start.
        if self.file.write(&place).is_ok() {
            self.written.replace(place);
        }
    }

    fn carry_out(&self, todo: Vec<Do>) {
        for one in todo {
            match one {
                Do::Browse(page) => self.browse(&page),
                order => self.net.order(order),
            }
        }
    }

    fn browse(&self, page: &str) {
        self.end_visit();
        let number = self.visits.get() + 1;
        self.visits.set(number);
        let window = self.window.borrow().clone();
        let visit = window.and_then(|window| {
            let done = move |address| visited(number, address);
            Visit::open(page, window.window(), done)
        });
        match visit {
            Some(visit) => {
                self.visit.replace(Some((number, visit)));
            }
            None => {
                let todo = self.client.borrow_mut().no_browser();
                self.carry_out(todo);
            }
        }
    }

    fn end_visit(&self) {
        // Taken first, so that nothing it still says counts.
        let visit = self.visit.take();
        if let Some((_, visit)) = visit {
            visit.cancel();
        }
    }

    fn draw(&self) {
        let open = self.client.borrow_mut().open();
        let window = self.window.borrow().clone();
        // Until the sign-ins are here, which takes an instant, the window stays empty.
        if let (Some(open), Some(window)) = (open, window) {
            window.draw(open, |account| self.client.borrow().has(account));
        }
    }

    /// The app has a window, which shows everything as it was.
    pub fn connect(&self, scene: &UIWindowScene, mtm: MainThreadMarker) {
        let window = Rc::new(Window::new(scene, mtm));
        self.window.replace(Some(window));
        self.draw();
    }

    pub fn disconnect(&self) {
        self.end_visit();
        drop(self.window.take());
    }

    pub fn shown(&self, shown: bool) {
        if !shown {
            let window = self.window.borrow().clone();
            if let Some(typed) = window.and_then(|window| window.typed()) {
                self.client.borrow_mut().remember(&typed);
            }
        }
        self.run(|client, now| client.shown(shown, now));
    }
}
