//! The app while its process lives, on the main thread. It passes what happened to the
//! client of `aulora-screens`, carries out what that decides, and has the scene draw what it
//! describes. iOS can take the window away and give another one, and nothing is lost,
//! because all of it is here.
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use aulora_account::{Chance, Do, Now, shelf, thread::Net};
use aulora_api::identity::Device;
use aulora_screens::{
    Client, Place,
    chat::{Board, Hint, Room, Said},
    stores::Stores,
    view::{Action, Kind, Open, Typed},
};
use aulora_storage::VaultKeys;
use aulora_ui_uikit::{saved::File, speech, turn};
use block2::RcBlock;
use objc2::runtime::Bool;
use objc2::{ClassType, MainThreadMarker, MainThreadOnly};
use objc2_foundation::{
    NSDictionary, NSNumber, NSSearchPathDirectory, NSSearchPathDomainMask,
    NSSearchPathForDirectoriesInDomains, NSString, NSURL, NSURLIsExcludedFromBackupKey,
};
use objc2_ui_kit::{UIApplication, UIDevice, UIPasteboard, UIWindowScene};

use crate::scene::{self, Window};
use crate::{
    keychain::{Keychain, StoreSecrets},
    network::{Network, Path as Way, Power, is_saving},
    trust::AppleTrust,
    vault::Vault,
    visit::Visit,
};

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
    /// Nothing here waits for them. They have threads of their own.
    stores: RefCell<Stores<VaultKeys<StoreSecrets>>>,
    pause: Pause,
    /// Where the lists of messages have to go.
    moves: RefCell<Vec<Hint>>,
    /// The conversation in front is asked to look at its list soon.
    soon: Cell<bool>,
    window: RefCell<Option<Rc<Window>>>,
    /// The sheet for signing in with a provider, with its number.
    visit: RefCell<Option<(u64, Visit)>>,
    visits: Cell<u64>,
    /// Where someone is, for the next run, and what the file has of it.
    file: File,
    written: RefCell<Option<Place>>,
    /// Tells about the network for as long as the process lives.
    _network: Option<Network>,
    /// The same for Low Power Mode.
    _power: Power,
    /// Whether the network costs something. It does until iOS has said otherwise.
    metered: Cell<bool>,
}

/// When the client wants to be called although nothing happened.
#[derive(Default)]
struct Pause {
    at: Cell<Option<u64>>,
    /// Only the last one counts. The others can't be stopped.
    number: Cell<u64>,
}

impl Pause {
    fn set(&self, at: Option<u64>) {
        if self.at.replace(at) == at {
            return;
        }
        let number = self.number.get() + 1;
        self.number.set(number);
        if let Some(at) = at {
            turn::pause(at.saturating_sub(ticks()), number, over);
        }
    }
}

/// A pause is over.
fn over(number: u64) {
    let Some(app) = running() else { return };
    if app.pause.number.get() == number {
        news();
    }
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

/// Messages can be loaded again, and their keys never leave this phone. So a backup has no use
/// for them.
fn without_backup(folder: &Path) {
    if std::fs::create_dir_all(folder).is_err() {
        return;
    }
    let url = NSURL::fileURLWithPath(&NSString::from_str(&folder.to_string_lossy()));
    let yes = NSNumber::new_bool(true);
    // SAFETY: a constant on every iOS, with the kind of value that it expects. If it fails, the
    // backup is only larger than it has to be.
    let _ = unsafe { url.setResourceValue_forKey_error(Some(&yes), NSURLIsExcludedFromBackupKey) };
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
    let messages = folder.join("stores");
    without_backup(&messages);
    let place = shelf::Place::new(messages, || VaultKeys(StoreSecrets));
    let stores = Stores::new(Some(place), || {
        turn::wake(news);
        true
    });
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
        stores: RefCell::new(stores),
        pause: Pause::default(),
        moves: RefCell::default(),
        soon: Cell::new(false),
        window: RefCell::new(None),
        visit: RefCell::new(None),
        visits: Cell::new(0),
        file,
        written: RefCell::new(None),
        _network: Network::watch(network),
        _power: Power::watch(power),
        metered: Cell::new(true),
    });
    APP.set(Some(app.clone()));
    app.carry_out(first);
    app
}

/// The network or a store has something to say, or a pause is over.
fn news() {
    let Some(app) = running() else { return };
    let (events, stored) = (app.net.events(), app.stores.borrow().events());
    // Whatever still has to wait sets it again.
    app.pause.at.set(None);
    app.run(|client, now| {
        let mut todo = Vec::new();
        for event in events {
            todo.extend(client.handle(event, now));
        }
        for event in stored {
            todo.extend(client.stored(event, now));
        }
        todo.extend(client.tick(now));
        todo
    });
}

/// The network came, went, or is another one.
fn network(way: Way) {
    if let Some(app) = running() {
        app.metered.set(way.metered);
        app.run(|client, now| client.network(way.there, now));
        app.tell_limits();
    }
}

/// Low Power Mode was turned on or off.
fn power() {
    if let Some(app) = running() {
        app.tell_limits();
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

/// Opens a link of a message in whatever app the person uses for it.
fn open_page(address: &str, mtm: MainThreadMarker) {
    fn failed() {
        if let Some(mtm) = MainThreadMarker::new() {
            speech::say("No app on this phone opens that link", mtm);
        }
    }
    let Some(url) = NSURL::URLWithString(&NSString::from_str(address)) else {
        return failed();
    };
    let opened = RcBlock::new(|opened: Bool| {
        if !opened.as_bool() {
            failed();
        }
    });
    let app = UIApplication::sharedApplication(mtm);
    // SAFETY: there are no options. UIKit copies the block, and calls it on the main thread.
    unsafe { app.openURL_options_completionHandler(&url, &NSDictionary::new(), Some(&opened)) };
}

fn copy(text: &str) {
    // SAFETY: takes any text.
    unsafe { UIPasteboard::generalPasteboard().setString(Some(&NSString::from_str(text))) };
}

/// Whether the room that a hint is about is still open.
fn is_open(open: &Open, hint: &Hint) -> bool {
    let (Hint::Show(room, _) | Hint::End(room) | Hint::Write(room)) = hint else {
        return false;
    };
    let mut screens = open.stack.iter().flat_map(|(_, screens)| screens);
    screens.any(|view| view.shape.room.as_ref() == Some(room))
}

// What a conversation asks and says.

/// Where the list of this room has to go now.
pub fn moves(room: &Room) -> Vec<Hint> {
    let Some(app) = running() else { return vec![] };
    let mut own = Vec::new();
    app.moves.borrow_mut().retain(|hint| {
        let is_own =
            matches!(hint, Hint::Show(of, _) | Hint::End(of) | Hint::Write(of) if of == room);
        if is_own {
            own.push(hint.clone());
        }
        !is_own
    });
    own
}

pub fn board(room: &Room) -> Option<Board> {
    running()?.client.borrow_mut().board(room, now())
}

/// One row of a room.
pub fn said(room: &Room, at: usize) -> Option<Said> {
    running()?.client.borrow().said(room, at)
}

pub fn write(room: &Room, text: String) {
    if let Some(app) = running() {
        app.run(|client, now| client.write(room, text, now));
    }
}

/// The field got this text from the client itself. Nothing is drawn, because that is going on.
pub fn wrote(room: &Room, text: String) {
    if let Some(app) = running() {
        let todo = app.client.borrow_mut().write(room, text, now());
        app.carry_out(todo);
    }
}

pub fn send(room: &Room) {
    if let Some(app) = running() {
        app.run(|client, now| client.send(room, now));
    }
}

/// Where the caret is in the field, or nothing if someone has selected something or left it.
pub fn caret(room: &Room, caret: Option<usize>) {
    if let Some(app) = running() {
        app.run(|client, now| client.caret(room, caret, now));
    }
}

/// Takes one of the names that are offered.
pub fn complete(room: &Room, at: usize) {
    if let Some(app) = running() {
        app.run(|client, now| client.complete(room, at, now));
    }
}

/// What the search of this workspace looks for.
pub fn searched() -> String {
    let app = running();
    app.map_or_else(String::new, |app| app.client.borrow().searched().into())
}

/// The field of the search has this text now. UIKit also says so when nothing has changed.
pub fn search(words: &str) {
    if searched() == words {
        return;
    }
    if let Some(app) = running() {
        app.run(|client, now| client.search(words, now));
    }
}

/// Gives up a reply or an edit.
pub fn cancel(room: &Room) {
    if let Some(app) = running() {
        app.run(|client, now| client.cancel(room, now));
    }
}

/// The end of this row is the last in view.
pub fn look(room: &Room, last: Option<i64>) {
    if let Some(app) = running() {
        app.run(|client, now| client.look(room, last, now));
    }
}

pub fn wants_look(room: &Room) -> bool {
    running().is_some_and(|app| app.client.borrow().wants_look(room))
}

pub fn has_newer(room: &Room) -> bool {
    running().is_some_and(|app| app.client.borrow().has_newer(room))
}

/// Loads more where someone is near one end of the list, if there is any.
pub fn near(room: &Room, start: bool, end: bool) {
    let Some(app) = running() else { return };
    let (start, end) = {
        let client = app.client.borrow();
        (
            start && client.has_older(room),
            end && client.has_newer(room),
        )
    };
    if !start && !end {
        return;
    }
    app.run(|client, now| {
        let mut todo = Vec::new();
        if start {
            todo.extend(client.near_start(room, now));
        }
        if end {
            todo.extend(client.near_end(room, now));
        }
        todo
    });
}

pub fn reading(room: &Room) -> Option<(i64, f32)> {
    running()?.client.borrow().reading(room)
}

pub fn leave_reading(room: &Room, top: Option<(i64, f32)>) {
    if let Some(app) = running() {
        app.client.borrow_mut().leave_reading(room, top);
    }
}

/// Has the conversation in front look at its list, once UIKit is done with what it does now.
pub fn soon() {
    if let Some(app) = running()
        && !app.soon.replace(true)
    {
        turn::wake(later);
    }
}

fn later() {
    let Some(app) = running() else { return };
    app.soon.set(false);
    let window = app.window.borrow().clone();
    if let Some(talk) = window.and_then(|window| window.talk()) {
        talk.later();
    }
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
        let (errands, wake) = {
            let mut client = self.client.borrow_mut();
            (client.errands(), client.wake())
        };
        for errand in errands {
            self.stores.borrow_mut().carry_out(errand);
        }
        self.pause.set(wake);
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
        let (Some(open), Some(window)) = (open, window) else {
            return;
        };
        let hints = self.client.borrow_mut().hints();
        let mut after = Vec::new();
        for hint in hints {
            match hint {
                Hint::Say(_) | Hint::Copy(_) | Hint::Open(_) => after.push(hint),
                to => self.moves.borrow_mut().push(to),
            }
        }
        // Nobody goes anywhere in a room that has closed meanwhile.
        self.moves.borrow_mut().retain(|hint| is_open(&open, hint));
        window.draw(open, |account| self.client.borrow().has(account));
        for hint in after {
            let text = match hint {
                Hint::Copy(text) => {
                    copy(&text);
                    "Copied".to_owned()
                }
                Hint::Open(address) => {
                    open_page(&address, window.window().mtm());
                    continue;
                }
                Hint::Say(text) => text,
                _ => continue,
            };
            speech::say(&text, window.window().mtm());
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
            if let Some(window) = window {
                window.leave();
                if let Some(typed) = window.typed() {
                    self.client.borrow_mut().remember(&typed);
                }
            }
        }
        self.run(|client, now| client.shown(shown, now));
        if shown {
            self.tell_limits();
        }
    }

    /// The search fills its index in the background only if the phone can spare it.
    fn tell_limits(&self) {
        let (metered, saving) = (self.metered.get(), is_saving());
        self.run(|client, now| client.limits(metered, saving, now));
    }
}
