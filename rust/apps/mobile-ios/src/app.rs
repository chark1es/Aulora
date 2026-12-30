//! The app while its process lives, on the main thread. It passes what happened to the
//! client of `aulora-screens`, carries out what that decides, and has the scene draw what it
//! describes. iOS can take the window away and give another one, and nothing is lost,
//! because all of it is here.
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use aulora_account::{Do, Notes, Now, shelf, thread::Net};
use aulora_api::{Id, board::MAX_FILES, chat::MAX_ATTACHMENTS, identity::Device};
use aulora_api_client::{is_authenticator, is_link};
use aulora_from_1x_phone::Store as OldStore;
use aulora_media::{engine::TileKey, video::PlaneSink};
use aulora_screens::{
    Client, Place, TURN,
    alerts::Alert,
    arriving::Disk,
    board::{Source, Wall, Walled},
    calling::{Call, Sound},
    chat::{Board, Hint, Room, Said},
    drive::{self, Goes},
    files::File as Shown,
    hiding::UNKEPT,
    input::Change,
    paper::{At, Format, Page, Paper, Typing},
    pictures::{Key, What},
    playing::Track,
    reacting::{self, Cell as Emoji, Support, Tone},
    reopening::Note,
    stores::Stores,
    view::{Action, Face, Kind, Open, Row, Typed, Wide},
};
use aulora_storage::VaultKeys;
use aulora_ui_uikit::{saved::File, speech, theme, turn};
use block2::RcBlock;
use objc2::rc::{Retained, Weak};
use objc2::runtime::{AnyObject, Bool};
use objc2::{ClassType, MainThreadMarker, MainThreadOnly, msg_send};
use objc2_foundation::{
    NSArray, NSBundle, NSDictionary, NSError, NSItemProvider, NSNumber, NSSearchPathDirectory,
    NSSearchPathDomainMask, NSSearchPathForDirectoriesInDomains, NSString, NSURL, NSURLCache,
    NSURLIsExcludedFromBackupKey, ns_string,
};
use objc2_ui_kit::{
    UIActivityType, UIActivityViewController, UIApplication, UIBackgroundTaskIdentifier,
    UIBackgroundTaskInvalid, UIDevice, UIImage, UIPasteboard, UIPasteboardOptionLocalOnly,
    UISelectionFeedbackGenerator, UIWindowScene,
};

use crate::scene::{self, Window};
use crate::{
    call::{self, CallScreen},
    camera,
    emojis::Grid,
    face,
    files::{Done, Files, LARGE, Purpose},
    gate,
    keychain::{Keychain, StoreSecrets},
    look::Look,
    network::{Network, Path as Way, Power, is_saving},
    notices::{self, Notices},
    pick::{self, Goal, Sheet},
    play,
    shared::{self, CHANCE, now, random, ticks},
    sound::{self, Interruptions},
    trust::AppleTrust,
    vault::{self, Vault},
    visit::Visit,
};

/// What a server's minimum is compared with. Packages name the version of their release when
/// they are built. With a fixed one, an updated app would be told to update for ever.
pub const VERSION: &str = match option_env!("AULORA_VERSION") {
    Some(version) => version,
    None => "2.0.0",
};

/// Where people get a newer version, as in 1.x.
const STORE: &str = "https://testflight.apple.com/join/YUp4ugyv";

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
    /// The same, for files in messages.
    files: Files,
    /// The same, for what 1.x has left on this phone.
    past: Disk,
    /// The sheet in which someone picks files holds what hears from it only weakly.
    picking: RefCell<Option<Sheet>>,
    /// Somebody will look soon how far photos are, or load pictures.
    watches: Cell<bool>,
    fetches: Cell<bool>,
    rest: Rest,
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
    /// Lies on the disk while a page of the last run may still end the app.
    note: RefCell<Note>,
    /// What someone chose for calls.
    tuning: File,
    /// Whether they hide the app in the app switcher.
    hiding: File,
    notices: Notices,
    /// Tells about the network for as long as the process lives.
    _network: Option<Network>,
    /// The same when something else needs the sound.
    _interruptions: Interruptions,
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

/// What goes on for a while after someone has left the app, so that files get where they go, and the
/// last words onto the disk.
struct Rest {
    /// iOS lets the app run until this ends, or until it runs out.
    task: Cell<Option<UIBackgroundTaskIdentifier>>,
    /// The time ran out, so the client has stopped everything.
    is_paused: Cell<bool>,
}

impl Rest {
    fn begin(&self, mtm: MainThreadMarker) {
        if self.task.get().is_some() {
            return;
        }
        let expires = RcBlock::new(expired);
        let app = UIApplication::sharedApplication(mtm);
        let name = NSString::from_str("Files in messages");
        let task = app.beginBackgroundTaskWithName_expirationHandler(Some(&name), Some(&expires));
        // SAFETY: a constant on every iOS.
        let none = unsafe { UIBackgroundTaskInvalid };
        self.task.set(Some(task).filter(|task| *task != none));
    }

    /// Says that iOS can stop the app now. Without that it would end it.
    fn end(&self) {
        if let (Some(task), Some(mtm)) = (self.task.take(), MainThreadMarker::new()) {
            UIApplication::sharedApplication(mtm).endBackgroundTask(task);
        }
    }
}

/// The time is almost over. Everything is written down, and [`Hint::Rested`] ends the rest.
fn expired() {
    let Some(app) = running() else { return };
    app.rest.is_paused.set(true);
    app.run(|client, now| client.pause(now));
    if app.window.borrow().is_none() {
        // Nobody asks for hints then.
        app.rest.end();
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

/// iOS deletes this folder with the app, which the vault relies on.
fn own_folder() -> PathBuf {
    folder_of(NSSearchPathDirectory::ApplicationSupportDirectory)
}

fn folder_of(kind: NSSearchPathDirectory) -> PathBuf {
    let folders =
        NSSearchPathForDirectoriesInDomains(kind, NSSearchPathDomainMask::UserDomainMask, true);
    let folder = folders.firstObject().map(|path| path.to_string());
    folder.map_or_else(std::env::temp_dir, PathBuf::from)
}

/// Looks for what 1.x has left. This app took its place, so it has the same folders.
fn past(folder: &Path) -> Disk {
    let id = NSBundle::mainBundle().bundleIdentifier();
    let id = id.map_or_else(String::new, |id| id.to_string());
    let store = OldStore::of_iphone(&folder.join(id));
    let documents = folder_of(NSSearchPathDirectory::DocumentDirectory);
    // It has a copy of unsent messages for a while.
    without_backup(&folder.join("from-1x"));
    let cache = folder_of(NSSearchPathDirectory::CachesDirectory);
    Disk::start(store, documents, folder, cache, || {
        turn::wake(news);
        true
    })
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
    let left = vault::left(&mark);
    // The process for pushes reads the keychain by itself.
    let left = match shared::here() {
        Some(here) => left.telling(here),
        None => left,
    };
    let own = left.clone();
    // Without this thread the main one writes them, as before.
    let notes = Notes::start().unwrap_or_else(|_| Notes::at_once());
    let net = Net::start(
        VERSION,
        format!("Aulora/{VERSION} (iOS)"),
        move || Vault::new(Keychain, mark, own),
        AppleTrust::new,
        || {
            turn::wake(news);
            true
        },
    )
    // Without this thread the app can do nothing, so a crash that iOS reports is better.
    .expect("the network's thread starts")
    .noting(left, notes.clone());
    let messages = folder.join("stores");
    without_backup(&messages);
    let files = folder.join("files");
    without_backup(&files);
    let files = Files::start(&files, messages.clone(), news);
    let place = shelf::Place::new(messages, || VaultKeys(StoreSecrets));
    let stores = Stores::new(Some(place), || {
        turn::wake(news);
        true
    })
    .noting(notes);
    let device = Device {
        // iOS only tells the kind of device. People see it in the list of their sessions.
        name: UIDevice::currentDevice(mtm).model().to_string(),
        platform: "ios".into(),
    };
    let (mut client, first) = Client::new(device, CHANCE, AUTHORITY);
    client.version(VERSION);
    let notices = Notices::new(folder.join("notices"));
    without_backup(notices.folder());
    client.use_notices(notices.kept().as_deref(), shared::zone());
    client.use_reminders(notices.reminders());
    client.use_zone(shared::zone_name(), shared::offset);
    client.use_region(&shared::region());
    let file = File::new(folder.join("open"));
    let note = Note::begin(folder.join("reopening"), file.read(), &mut client);
    let tuning = File::new(folder.join("calls"));
    // One that can't be read isn't the same as none.
    let kept = tuning.path().exists().then(|| tuning.read::<String>());
    client.use_call_settings(kept.map(Option::unwrap_or_default).as_deref());
    let hiding = File::new(folder.join("hiding"));
    let kept = hiding.path().exists().then(|| hiding.read::<String>());
    client.use_hiding(kept.map(Option::unwrap_or_default).as_deref());
    if let Some(own) = installation(&folder) {
        client.with_calls(own, engine(), || turn::wake(calls_work));
        if cfg!(feature = "calls") {
            client.with_camera();
            client.with_small_window();
        }
    }
    sound::prepare();
    let app = Rc::new(App {
        client: RefCell::new(client),
        net,
        stores: RefCell::new(stores),
        files,
        past: past(&folder),
        picking: RefCell::new(None),
        watches: Cell::new(false),
        fetches: Cell::new(false),
        rest: Rest {
            task: Cell::new(None),
            is_paused: Cell::new(false),
        },
        pause: Pause::default(),
        moves: RefCell::default(),
        soon: Cell::new(false),
        window: RefCell::new(None),
        visit: RefCell::new(None),
        visits: Cell::new(0),
        file,
        written: RefCell::new(None),
        note: RefCell::new(note),
        tuning,
        hiding,
        notices,
        _network: Network::watch(network),
        _interruptions: Interruptions::watch(),
        _power: Power::watch(power),
        metered: Cell::new(true),
    });
    APP.set(Some(app.clone()));
    app.carry_out(first);
    turn::wake(probe);
    app
}

/// The rest of what a server has sent, after the main thread had a moment for everything else.
fn more_news(_: u64) {
    news();
}

/// Whether a check holds what comes from the disk and from the server, to look at the app before
/// that. It does for as long as the file is there that `AULORA_HOLD` names, but lets the sign-ins
/// through. Only a build for checks knows of this.
#[cfg(debug_assertions)]
fn is_held() -> bool {
    use std::sync::atomic::{AtomicBool, Ordering};
    static LOOKS: AtomicBool = AtomicBool::new(false);
    fn again(_: u64) {
        LOOKS.store(false, Ordering::Relaxed);
        news();
    }
    let file = std::env::var_os("AULORA_HOLD");
    let is_held = file.is_some_and(|file| Path::new(&file).exists());
    if is_held && !LOOKS.swap(true, Ordering::Relaxed) {
        turn::pause(200, 0, again);
    }
    is_held
}

#[cfg(not(debug_assertions))]
fn is_held() -> bool {
    false
}

/// The network, a store or a file has something to say, or a pause is over.
fn news() {
    let Some(app) = running() else { return };
    let is_held = is_held();
    let stored = if is_held {
        vec![]
    } else {
        app.stores.borrow().events()
    };
    let files = app.files.events(&app.client.borrow(), random);
    let left = app.past.found();
    let left_behind = app.past.left_behind();
    // UIKit hears of these once the client is done.
    let mut after = Vec::new();
    let mut has_more = false;
    // Nothing is drawn before the sign-ins are here, and they come the same way.
    let is_net_held = is_held && app.client.borrow().signed_in().is_some();
    let events = |most| {
        if is_net_held {
            (vec![], false)
        } else {
            app.net.some_events(most)
        }
    };
    // Whatever still has to wait sets it again.
    app.pause.at.set(None);
    app.run(|client, now| {
        let (mut todo, more) = client.hear_some(events, now);
        has_more = more;
        for event in stored {
            todo.extend(client.stored(event, now));
        }
        if let Some(left) = left {
            todo.extend(client.found_past(left.past, now));
            let (more, is_done) = client.choices_from_1x(left.choices.as_deref(), now);
            todo.extend(more);
            if is_done {
                app.past.took_choices();
            }
        }
        if let Some(words) = left_behind {
            client.say_left_behind(words);
        }
        if let Some(users) = client.signed_in() {
            app.past.signed_in(users);
        }
        for done in files {
            todo.extend(match done {
                Done::Picked(account, file, picked) => client.picked(account, file, picked, now),
                Done::Asks(account, file, picked) => {
                    client.ask_about(account, file, picked);
                    vec![]
                }
                Done::Lost(account, file, lost) => client.lost(account, file, lost, now),
                Done::Read(account, read, bytes) => client.read(account, &read, bytes, now),
                Done::Wrote(account, load) => client.wrote(account, load, now),
                Done::Track(account, load, what) => client.loaded_track(account, load, what, now),
                Done::Holds(account, load, can_clean) => {
                    client.ask_before_handing(account, load, can_clean, now)
                }
                Done::Copied(account, what) => client.copied(account, what, now),
                Done::Portrait(account, picture) => client.portrait(account, picture, now),
                Done::Unsaved(why) => {
                    client.inform(&why);
                    vec![]
                }
                done => {
                    after.push(done);
                    vec![]
                }
            });
        }
        todo.extend(app.notices.take_over(client, now));
        todo.extend(client.tick(now));
        todo
    });
    if has_more {
        turn::pause(TURN, 0, more_news);
    }
    for done in after {
        match done {
            Done::Large(look, picture) => {
                if let Some(look) = look.load() {
                    look.loaded(picture);
                }
            }
            Done::Ready(path, name) => app.share(path, &name),
            _ => {}
        }
    }
}

/// iOS opened the app with this address.
pub fn opened(address: String) {
    if let Some(app) = running() {
        gate::by_hand(|| app.run(|client, now| client.returned(address, now)));
    }
}

/// The network came, went, or is another one.
fn network(way: Way) {
    if let Some(app) = running() {
        app.metered.set(way.metered);
        if way.there {
            // What failed can work now.
            app.files.small().borrow_mut().try_again();
        }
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
        gate::by_hand(|| app.run(|client, now| client.settle(workspace, screens, now)));
    }
}

/// Someone tapped something. `typed` is what the fields of its form hold.
pub fn act(action: &Action, typed: &Typed) {
    if let Some(app) = running() {
        // Whoever can tap doesn't look at the sheet any more.
        app.end_visit();
        gate::by_hand(|| app.run(|client, now| client.act(action, typed, now)));
    }
}

/// What was typed before, for a field that may show it again.
pub fn typed(kind: Kind) -> String {
    let app = running();
    app.map_or_else(String::new, |app| app.client.borrow().typed(kind).into())
}

/// A silent push came. What the process for pushes has shown is taken over first, so that it can go
/// too.
pub fn pushed(server: &str, wake: Option<Id>, kind: &str, mtm: MainThreadMarker) {
    let app = start(mtm);
    app.notices.comes();
    app.run(|client, now| {
        let mut todo = app.notices.take_over(client, now);
        todo.extend(client.pushed(server, wake, Some(kind), now));
        todo
    });
}

/// Lets the client decide something, if the app has started.
pub fn tell(decide: impl FnOnce(&mut Client, Now) -> Vec<Do>) {
    if let Some(app) = running() {
        app.run(decide);
    }
}

/// Opens a web page or a mail, and nothing else: any other scheme is the way into some app.
pub fn open_page(address: &str, mtm: MainThreadMarker) {
    fn failed() {
        if let Some(mtm) = MainThreadMarker::new() {
            speech::say("No app on this phone opens that link", mtm);
        }
    }
    if is_link(address) {
        open_in(address, failed, mtm);
    } else {
        failed();
    }
}

/// Opens a page of the system's settings. `address` is one of UIKit's constants.
pub fn open_settings(address: &str, mtm: MainThreadMarker) {
    open_in(address, || {}, mtm);
}

/// Nobody has to have such an app, so the screen itself says it too.
fn open_authenticator(address: &str, mtm: MainThreadMarker) {
    fn failed() {
        if let Some(app) = running() {
            app.inform("No authenticator app is on this phone. Type the key into yours.");
        }
    }
    if is_authenticator(address) {
        open_in(address, failed, mtm);
    } else {
        failed();
    }
}

/// Opens an address in whichever app takes it. Check it first.
fn open_in(address: &str, failed: fn(), mtm: MainThreadMarker) {
    let Some(url) = NSURL::URLWithString(&NSString::from_str(address)) else {
        return failed();
    };
    let opened = RcBlock::new(move |opened: Bool| {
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

/// The same for something that nobody else may see: it stays off the person's other devices.
fn copy_secret(text: &str) {
    let text = NSString::from_str(text);
    let kind = ns_string!("public.utf8-plain-text");
    let items = NSArray::from_retained_slice(&[NSDictionary::from_slices(&[kind], &[&*text])]);
    let yes = NSNumber::new_bool(true);
    let board = UIPasteboard::generalPasteboard();
    // SAFETY: a constant on every iOS, and a method of UIPasteboard with what it expects: a
    // list of items by their kinds, and an option whose value is a Boolean.
    unsafe {
        let options = NSDictionary::from_slices(&[UIPasteboardOptionLocalOnly], &[&*yes]);
        let () = msg_send![&*board, setItems: &*items, options: &*options];
    }
}

/// Hands a text to the system, for an app that someone chooses.
fn share(window: &Window, text: &str) {
    let item: Retained<AnyObject> =
        Retained::into_super(Retained::into_super(NSString::from_str(text)));
    let items = NSArray::from_retained_slice(&[item]);
    let new = window.window().mtm().alloc::<UIActivityViewController>();
    // SAFETY: a text is an item that the sheet knows.
    let sheet = unsafe {
        UIActivityViewController::initWithActivityItems_applicationActivities(new, &items, None)
    };
    window.present(&sheet);
}

/// Whether the room that a hint is about is still open.
fn is_open(open: &Open, hint: &Hint) -> bool {
    let (Hint::Show(room, _) | Hint::End(room) | Hint::Write(room) | Hint::Ask(room, _)) = hint
    else {
        return false;
    };
    let mut screens = open.stack.iter().flat_map(|(_, screens)| screens);
    screens.any(|view| view.shape.room.as_ref() == Some(room))
}

// What a board asks and says.

pub fn wall(account: u64, board: &Id) -> Option<Wall> {
    let app = running()?;
    app.client.borrow_mut().wall(account, board)
}

/// One card of a board.
pub fn walled(account: u64, board: &Id, column: &str, at: usize) -> Option<Walled> {
    running()?
        .client
        .borrow()
        .walled(account, board, column, at)
}

/// What someone can do with a card.
pub fn card_menu(account: u64, card: &Id) -> Vec<Row> {
    let app = running();
    app.map_or_else(Vec::new, |app| {
        app.client.borrow_mut().card_menu(account, card)
    })
}

pub fn show_column(account: u64, board: &Id, column: &str) {
    if let Some(app) = running() {
        app.run(|client, _| {
            client.show_column(account, board, column);
            vec![]
        });
    }
}

/// Somebody let a card go above these rows of a column.
pub fn drop_card(account: u64, board: &Id, card: &Id, to: (&str, &[i64])) {
    if let Some(app) = running() {
        app.run(|client, now| client.drop_card(account, board, card, to, now));
    }
}

pub fn choose_day(day: &str) {
    if let Some(app) = running() {
        app.run(|client, now| client.choose_day(day, now));
    }
}

// What a conversation asks and says.

/// Where the list of this room has to go now.
pub fn moves(room: &Room) -> Vec<Hint> {
    let Some(app) = running() else { return vec![] };
    let mut own = Vec::new();
    app.moves.borrow_mut().retain(|hint| {
        let is_own =
            matches!(hint, Hint::Show(of, _) | Hint::End(of) | Hint::Write(of) | Hint::Ask(of, _) if of == room);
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

/// Whether the next reply goes to the channel too.
pub fn also(room: &Room, on: bool) {
    if let Some(app) = running() {
        app.run(|client, _| {
            client.also(room, on);
            vec![]
        });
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

// Emojis.

/// What the picker shows, if one is open.
pub fn emojis() -> Option<Grid> {
    let app = running()?;
    let client = app.client.borrow();
    let picker = client.picker()?;
    Some(Grid {
        rows: picker.rows().to_vec(),
        emojis: picker.cells().to_vec(),
        sections: picker.sections(),
        columns: picker.columns(),
        tone: picker.tone(),
        query: picker.query().to_owned(),
    })
}

/// This emoji in each skin tone that it can have here.
pub fn emoji_choices(emoji: &Emoji) -> Vec<Emoji> {
    let Some(app) = running() else { return vec![] };
    let client = app.client.borrow();
    client
        .picker()
        .map_or_else(Vec::new, |picker| picker.choices(emoji))
}

/// The same emoji without a skin tone and with each.
pub fn hands(hand: &str) -> Vec<(Option<Tone>, String)> {
    let Some(found) = reacting::find(hand) else {
        return vec![];
    };
    let tones = Tone::ALL.into_iter().map(Some);
    let all = std::iter::once(None).chain(tones);
    all.map(|tone| (tone, found.emoji.with(tone))).collect()
}

pub fn find_emoji(words: &str) {
    if let Some(app) = running() {
        app.run(|client, now| {
            client.find_emoji(words, now);
            vec![]
        });
    }
}

pub fn pick_emoji(emoji: &str) {
    if let Some(app) = running() {
        gate::by_hand(|| app.run(|client, now| client.pick_emoji(emoji, now)));
    }
}

pub fn emoji_tone(tone: Option<Tone>) {
    if let Some(app) = running() {
        app.run(|client, now| client.emoji_tone(tone, now));
    }
}

/// So many fit next to each other. UIKit says so while it lays out the screen, and may not
/// change it then.
pub fn emoji_columns(columns: usize) {
    fn say(columns: u64) {
        if let Some(app) = running() {
            app.run(|client, _| {
                client.emoji_columns(columns as usize);
                vec![]
            });
        }
    }
    turn::pause(0, columns as u64, say);
}

/// Finds out which emojis this phone can draw. It takes a moment, so it isn't done before the
/// first screen is there.
fn probe() {
    if let Some(app) = running() {
        let support = Support::probe(theme::draws_emoji);
        app.client.borrow_mut().draws_emojis(support);
    }
}

// Calls.

/// Gives the engine its way to LiveKit and to the phone's sound. A build without it says that it
/// can't make calls.
#[cfg(feature = "calls")]
fn engine() -> Option<aulora_calls::MakeHosts> {
    use aulora_media::phone::{Devices, hosts_with};

    // LiveKit's own way looks for certificate authorities in files, which iOS doesn't have. iOS
    // judges its certificate instead, like the server's. A refusal there isn't one of the
    // server, so it has a judge of its own.
    if !aulora_media::livekit::trust::trust(AppleTrust::new) {
        return None;
    }
    Some(Box::new(|control| {
        let devices = Devices {
            camera: Some(camera::cameras()),
            share: None,
        };
        hosts_with(control, devices)
    }))
}
#[cfg(not(feature = "calls"))]
fn engine() -> Option<aulora_calls::MakeHosts> {
    None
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

/// The engine has something to do or to show.
fn calls_work() {
    if let Some(app) = running() {
        app.run(|client, now| client.calls_work(now));
    }
}

/// What a player gets now.
pub fn track() -> Option<Track> {
    running()?.client.borrow().track().cloned()
}

pub fn may_play() -> bool {
    running().is_some_and(|app| app.client.borrow().may_play())
}

/// iOS's player has given it up.
pub fn cannot_play() {
    if let Some(app) = running() {
        app.run(|client, _| {
            client.cannot_play();
            vec![]
        });
    }
}

/// iOS has none for this kind of file, however much of it is here.
pub fn no_player() {
    if let Some(app) = running() {
        app.run(|client, _| {
            client.no_player();
            vec![]
        });
    }
}

/// The call that someone is in.
pub fn call() -> Option<Call> {
    #[cfg(feature = "trial")]
    if let Some(call) = crate::trial::call() {
        return Some(call);
    }
    running()?.client.borrow().call()
}

/// Whether its workspace lets a small window show pictures of it.
pub fn may_float() -> bool {
    running().is_some_and(|app| app.client.borrow().may_float())
}

/// The screen of that call, if it is in front.
pub fn call_screen() -> Option<Retained<CallScreen>> {
    let window = running()?.window.borrow().clone();
    window?.call()
}

/// Goes back to the call that someone is in.
pub fn open_call() {
    if let Some(call) = call() {
        act(&Action::OpenCall(call.account), &Typed::default());
    }
}

/// The small window with a picture of the call is there now, or is gone.
pub fn floats(on: bool) {
    if let Some(app) = running() {
        app.client.borrow_mut().floats(on);
    }
}

/// These pictures of the call are on the screen now, in these sizes in pixels.
pub fn see(wanted: &[(TileKey, (u32, u32))], sink: impl FnMut(&TileKey) -> PlaneSink) {
    if let Some(app) = running() {
        app.client.borrow_mut().see(wanted, sink);
    }
}

/// Something else has the phone's sound, or doesn't any more.
pub fn sound(sound: Sound) {
    if let Some(app) = running() {
        app.run(|client, now| client.call_sound(sound, now));
    }
}

/// Whether the sentences about a transcript can be read now. Nothing is drawn, because that is
/// going on.
pub fn notice_shown(shown: bool) {
    #[cfg(feature = "trial")]
    crate::trial::notice_shown(shown);
    if let Some(app) = running() {
        app.client.borrow_mut().notice_shown(shown);
    }
}

fn microphone(allowed: bool) {
    if let Some(app) = running() {
        app.run(|client, now| client.microphone(allowed, now));
    }
}

fn filming(allowed: bool) {
    if let Some(app) = running() {
        app.run(|client, now| client.camera(allowed, now));
    }
}

// Texts that stay, on a screen of their own.

/// What the screen shows now. Nothing if there is no such text any more.
pub fn page(account: u64, paper: &Paper) -> Option<Page> {
    let app = running()?;
    let client = app.client.borrow();
    client.page(account, paper, now())
}

/// Its fields have just been built, and are empty.
pub fn page_is_new(account: u64, paper: &Paper) {
    if let Some(app) = running() {
        app.client.borrow_mut().page_is_new(account, paper);
    }
}

pub fn wrote_page(at: At<'_>, typing: Typing) {
    if let Some(app) = running() {
        app.run(|client, now| client.wrote_page(at, typing, now));
    }
}

/// The field has what the client wanted there. Nothing is drawn, because that is going on.
pub fn filled_page(at: At<'_>, typing: Typing) {
    if let Some(app) = running() {
        let todo = app.client.borrow_mut().wrote_page(at, typing, now());
        app.carry_out(todo);
    }
}

/// What a button for Markdown changes in the field.
pub fn mark(at: At<'_>, format: Format) -> Option<Change> {
    running()?.client.borrow_mut().mark(at, format)
}

/// Nothing is drawn, because that can be going on.
pub fn chose(at: At<'_>, chosen: Range<usize>) {
    if let Some(app) = running() {
        app.client.borrow_mut().chose(at, chosen);
    }
}

pub fn take_offer(at: At<'_>, name: &str) {
    if let Some(app) = running() {
        app.run(|client, now| client.take_offer(at, name, now));
    }
}

// Files in messages.

/// Someone wants to add files to what they write here. `has` is how many it has already.
pub fn choose(goal: &Goal, from: pick::Origin, has: usize) {
    let Some(app) = running() else { return };
    app.run(|client, now| client.choosing(goal.account(), now));
    let window = app.window.borrow().clone();
    let Some(window) = window else { return };
    let most = match goal {
        Goal::Message(_) => MAX_ATTACHMENTS,
        Goal::Card(..) => MAX_FILES,
        Goal::Drive(_, Goes::New(_)) => drive::MOST_AT_ONCE,
        Goal::Drive(_, Goes::Version(..)) | Goal::Portrait(_) => 1,
    };
    app.pick(&window, from, goal.clone(), most.saturating_sub(has));
}

/// Someone picked this for their profile.
pub fn portrait(account: u64, photo: &NSItemProvider) {
    if let Some(app) = running() {
        app.files.take_portrait(account, pick::name(photo), photo);
    }
}

/// Someone took this photo.
pub fn shot(goal: &Goal, shot: Retained<UIImage>) {
    let Some(app) = running() else { return };
    let name = "Photo";
    if let Some(file) = app.attach(goal, name) {
        app.files
            .take_shot((goal.account(), file), name.to_owned(), shot);
    }
}

/// Someone picked, pasted or dropped these.
pub fn photos(goal: &Goal, photos: Vec<Retained<NSItemProvider>>) {
    let Some(app) = running() else { return };
    for photo in photos {
        let name = pick::name(&photo);
        let Some(file) = app.attach(goal, &name) else {
            break;
        };
        app.files.take_photo((goal.account(), file), name, &photo);
    }
    app.watch();
}

pub fn documents(goal: &Goal, paths: Vec<PathBuf>) {
    let Some(app) = running() else { return };
    let mut paths = paths.into_iter();
    for path in paths.by_ref() {
        let name = path.file_name().map(|name| name.to_string_lossy());
        let name = name.map_or_else(|| "File".into(), |name| name.into_owned());
        let Some(file) = app.attach(goal, &name) else {
            let _ = fs::remove_file(path);
            break;
        };
        app.files.take_document((goal.account(), file), name, path);
    }
    // There is no place for the rest, which only these copies are of.
    for path in paths {
        let _ = fs::remove_file(path);
    }
}

/// Looks how far photos are that iOS gets ready.
fn watch(_: u64) {
    let Some(app) = running() else { return };
    app.watches.set(false);
    let (news, waits) = app.files.progress();
    if !news.is_empty() {
        app.run(|client, _| {
            for ((account, file), fetched) in news {
                client.fetching(account, file, fetched);
            }
            vec![]
        });
    }
    if waits {
        app.watch();
    }
}

/// Someone doesn't want this file in the message.
pub fn take_out(account: u64, file: u64) {
    if let Some(app) = running() {
        app.files.drop_pick((account, file));
        app.run(|client, now| client.take_out(account, file, now));
    }
}

/// Someone sends it although it may say where it was taken.
pub fn send_anyway(account: u64, file: u64) {
    if let Some(app) = running() {
        app.run(|client, now| client.send_anyway(account, file, now));
    }
}

pub fn try_again(account: u64, file: u64) {
    if let Some(app) = running() {
        app.run(|client, now| client.try_again(account, file, now));
    }
}

/// A picture among the messages.
pub enum Preview {
    Here(Retained<UIImage>),
    Coming,
    /// There is none, or not now.
    Nothing,
}

/// The longest side of a picture among the messages, in pixels.
const SMALL: i32 = 800;

pub fn preview(account: u64, file: &Shown) -> Preview {
    let (Some(app), Some(variant)) = (running(), file.preview) else {
        return Preview::Nothing;
    };
    let key = Key {
        account,
        what: What::Message(file.id.clone(), variant),
        side: SMALL,
    };
    picture(&app, &key)
}

/// So many pixels has a point on the sharpest phones.
const SHARP: f64 = 3.;

/// Someone or something with this many points on each side, and whether their own picture is
/// still coming.
pub fn face(face: &Face, side: f64) -> (Retained<UIImage>, bool) {
    let key = face.key((side * SHARP) as i32);
    let found = running().zip(key).map(|(app, key)| picture(&app, &key));
    let is_coming = matches!(found, Some(Preview::Coming));
    let own = match found {
        Some(Preview::Here(own)) => Some(own),
        _ => None,
    };
    (face::draw(face, own, side), is_coming)
}

/// A picture that is as wide as this many points.
pub fn wide(wide: &Wide, width: f64) -> Preview {
    match running() {
        Some(app) => picture(&app, &wide.key((width * SHARP) as i32)),
        None => Preview::Nothing,
    }
}

/// Asks for one that isn't there yet.
fn picture(app: &App, key: &Key) -> Preview {
    if let Some(image) = app.files.picture(key) {
        return Preview::Here(image);
    }
    if app.files.small().borrow().has_failed(key) {
        return Preview::Nothing;
    }
    // The list asks while it lays out its rows, and may not change then.
    if !app.fetches.replace(true) {
        turn::wake(fetch);
    }
    Preview::Coming
}

/// Loads the pictures that the list has asked for.
fn fetch() {
    let Some(app) = running() else { return };
    app.fetches.set(false);
    let wanted = app.files.small().borrow().wanted();
    if wanted.is_empty() {
        return;
    }
    app.run(|client, now| {
        let mut todo = Vec::new();
        for key in wanted {
            let purpose = Purpose::Small(key.side.unsigned_abs());
            let (load, out) = app.load(client, key.account, &key.what, purpose, now);
            app.files.small().borrow_mut().begun(&key, load);
            todo.extend(out);
        }
        todo
    });
}

/// Loads the picture that this screen is for, and gives it the number of that. Nothing is
/// drawn, because that is going on.
pub fn look_at(look: &Look, account: u64, what: &What) -> Option<u64> {
    let app = running()?;
    let purpose = Purpose::Large(Weak::new(look));
    let (load, todo) = {
        let mut client = app.client.borrow_mut();
        app.load(&mut client, account, what, purpose, now())
    };
    app.carry_out(todo);
    load
}

/// Its screen is gone.
pub fn look_away(account: u64, load: u64) {
    if let Some(app) = running() {
        app.files.drop_load((account, load));
        let todo = app.client.borrow_mut().stop(account, load, now());
        app.carry_out(todo);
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
        None => client.visit_closed(now),
    });
    drop(ended);
}

impl App {
    /// Lets the client decide, does what it says, and draws the outcome.
    fn run(&self, decide: impl FnOnce(&mut Client, Now) -> Vec<Do>) {
        let todo = decide(&mut self.client.borrow_mut(), now());
        self.carry_out(todo);
        self.draw();
        play::follow();
        self.write_place();
        self.note.borrow_mut().follow(&self.client.borrow());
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

    fn inform(&self, text: &str) {
        self.run(|client, _| {
            client.inform(text);
            vec![]
        });
    }

    /// Shows a file above the field. Nothing if there is no place for it, which is said.
    fn attach(&self, goal: &Goal, name: &str) -> Option<u64> {
        let mut file = None;
        self.run(|client, now| {
            let (number, todo) = match goal {
                Goal::Message(room) => client.attach(room, name.to_owned(), now),
                Goal::Card(account, card) => {
                    let number = client.attach_to_card(*account, card, name.to_owned());
                    (number, vec![])
                }
                Goal::Drive(account, goes) => {
                    let number = client.add_file(*account, goes, name.to_owned());
                    (number, vec![])
                }
                // The picture of a profile never stands above a field.
                Goal::Portrait(_) => (None, vec![]),
            };
            file = number;
            todo
        });
        file
    }

    fn pick(&self, window: &Window, from: pick::Origin, goal: pick::Goal, most: usize) {
        if from == pick::Origin::Camera {
            if pick::is_camera_off() {
                return self.inform("Aulora may not use the camera. You can allow it in Settings.");
            }
            if !pick::has_camera(window.window().mtm()) {
                return self.inform("This phone has no camera.");
            }
        }
        match Sheet::new(from, goal, most, window.window().mtm()) {
            Some(sheet) => {
                window.present(&sheet.sheet);
                self.picking.replace(Some(sheet));
            }
            None => self.inform("This phone can’t show its photos here."),
        }
    }

    /// Looks again soon how far photos are.
    fn watch(&self) {
        const OFTEN: u64 = 500;
        if !self.watches.replace(true) {
            turn::pause(OFTEN, 0, watch);
        }
    }

    fn load(
        &self,
        client: &mut Client,
        account: u64,
        what: &What,
        purpose: Purpose,
        now: Now,
    ) -> (Option<u64>, Vec<Do>) {
        let owner = client.owner(account).map(str::to_owned);
        let Some(owner) = owner else {
            return (None, vec![]);
        };
        let side = match purpose {
            Purpose::Small(side) => side,
            Purpose::Large(_) => LARGE,
            Purpose::Save(_) => 0,
        };
        let (load, todo) = client.load(account, what, side, now);
        if let Some(load) = load {
            self.files.collect((account, load), owner, purpose);
        }
        (load, todo)
    }

    /// Someone wants to have a file. The sheet for that comes once it is here.
    fn save(&self, account: u64, what: &What, name: String) {
        self.run(|client, now| {
            client.inform("Loading the file…");
            let purpose = Purpose::Save(name);
            let (_, todo) = self.load(client, account, what, purpose, now);
            todo
        });
    }

    /// Lets someone decide where a file goes: to their photos, to Files, or to another app.
    fn share(&self, path: PathBuf, name: &str) {
        let window = self.window.borrow().clone();
        // In a folder of its own it can have its name, which the client has made safe.
        let folder = path.with_extension("named");
        let named = folder.join(name);
        let moved = fs::create_dir_all(&folder).and_then(|()| fs::rename(&path, &named));
        let url = NSURL::from_file_path(&named).filter(|_| moved.is_ok());
        let (Some(window), Some(url)) = (window, url) else {
            self.files.forget(path);
            self.files.forget(named);
            return self.inform("Couldn’t save the file. This phone may have no room for it.");
        };
        self.inform("The file is here.");
        let done = RcBlock::new(
            move |chosen: *mut UIActivityType,
                  completed: Bool,
                  _: *mut NSArray,
                  _: *mut NSError| {
                // Someone can come back from one thing and choose another, for which it has to be
                // there. Whatever stays goes at the next start.
                let is_over = completed.as_bool() || chosen.is_null();
                if let Some(app) = running().filter(|_| is_over) {
                    app.files.forget(named.clone());
                }
            },
        );
        let item: Retained<AnyObject> = Retained::into_super(Retained::into_super(url));
        let items = NSArray::from_retained_slice(&[item]);
        let new = window.window().mtm().alloc::<UIActivityViewController>();
        // SAFETY: a URL is an item that the sheet knows. The block is valid, and UIKit copies
        // it and calls it on the main thread, once for each thing that someone did.
        let sheet = unsafe {
            let sheet = UIActivityViewController::initWithActivityItems_applicationActivities(
                new, &items, None,
            );
            sheet.setCompletionWithItemsHandler(RcBlock::as_ptr(&done));
            sheet
        };
        window.present(&sheet);
    }

    fn carry_out(&self, todo: Vec<Do>) {
        // The stores first: whoever signs out has theirs marked before the sign-in is forgotten.
        let errands = self.client.borrow_mut().errands();
        for errand in errands {
            self.stores.borrow_mut().carry_out(errand);
        }
        for one in todo {
            match one {
                Do::Browse(page) => self.browse(&page),
                order => self.net.order(order),
            }
        }
        let (errands, chores, is_busy) = {
            let mut client = self.client.borrow_mut();
            let (errands, chores) = (client.errands(), client.chores());
            (errands, chores, client.is_busy())
        };
        for chore in chores {
            self.files.carry_out(chore);
        }
        for errand in errands {
            self.stores.borrow_mut().carry_out(errand);
        }
        // What somebody wrote last can still be on its way to the disk.
        if !is_busy && !self.stores.borrow().is_busy() && !self.rest.is_paused.get() {
            self.rest.end();
        }
        if let Some(mtm) = MainThreadMarker::new() {
            let mut alerts = VecDeque::from(self.client.borrow_mut().alerts());
            let mut gone = Vec::<String>::new();
            loop {
                let Some(alert) = alerts.pop_front() else {
                    if gone.is_empty() {
                        break;
                    }
                    let mut client = self.client.borrow_mut();
                    for id in gone.drain(..) {
                        client.taken_back(&id, now());
                    }
                    alerts.extend(client.alerts());
                    continue;
                };
                match &alert {
                    // iOS takes this without an answer. `Alert::Look` finds what is left.
                    Alert::TakeBack(id) => gone.push(id.clone()),
                    Alert::List(text) => {
                        let is_written = self.notices.list(text);
                        let mut client = self.client.borrow_mut();
                        client.listed(is_written, now());
                        // What has waited for the list.
                        alerts.extend(client.alerts());
                    }
                    Alert::Keep(text) => {
                        let is_written = self.notices.keep(text);
                        self.client.borrow_mut().kept_notices(is_written, now());
                    }
                    Alert::HideAll(_) => {
                        if let Some(owners) = self.client.borrow().owners() {
                            self.notices.purge(&owners);
                        }
                    }
                    _ => {}
                }
                self.notices.carry_out(alert, mtm);
            }
        }
        self.pause.set(self.client.borrow().wake());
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
        // Nothing stays in memory of whoever has signed out.
        let client = self.client.borrow();
        let mut small = self.files.small().borrow_mut();
        small.retain(|account| client.has(account));
        drop((small, client));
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
                | Hint::Choose(..)
                | Hint::Save { .. } => {
                    after.push(hint);
                }
                Hint::KeepCalls(text) => {
                    // Without any room left, it counts until the app ends.
                    let _ = self.tuning.write(&text);
                }
                Hint::KeepHiding(text) => {
                    if self.hiding.write(&text).is_err() {
                        self.client.borrow_mut().inform(UNKEPT);
                        turn::wake(draw);
                    }
                }
                Hint::Rested => self.rest.end(),
                Hint::Microphone
                | Hint::Camera
                | Hint::Float
                | Hint::Cue(..)
                | Hint::Tick
                | Hint::Store => {
                    after.push(hint);
                }
                Hint::Leave1x { messages } => self.past.leave(messages),
                Hint::Forget1x { user, address } => {
                    self.past.forget(user.as_str(), &address);
                    // What the system kept of 1.x's requests. This app makes none that way.
                    NSURLCache::sharedURLCache().removeAllCachedResponses();
                }
                to => self.moves.borrow_mut().push(to),
            }
        }
        // Nobody goes anywhere in a room that has closed meanwhile.
        self.moves.borrow_mut().retain(|hint| is_open(&open, hint));
        window.draw(open, |account| self.client.borrow().has(account));
        let call = self.client.borrow().call();
        let films = call.as_ref().and_then(|call| call.camera);
        camera::follow(films.is_some_and(|own| own.is_on), window.window().mtm());
        let line = call.map(|call| (call.account, call.line()));
        window.show_line(line.filter(|_| window.call().is_none()));
        call::follow();
        let ringing = self.client.borrow().ringing();
        window.show_ringing(ringing.as_ref());
        // Its card can lie on the sentences about a transcript.
        if let Some(call) = window.call() {
            call.say_notice();
        }
        for hint in after {
            let text = match hint {
                Hint::Copy(text) => {
                    copy(&text);
                    "Copied".to_owned()
                }
                Hint::CopySecret(text) => {
                    copy_secret(text.expose());
                    "Copied".to_owned()
                }
                Hint::Share(text) => {
                    share(&window, text.expose());
                    continue;
                }
                Hint::Authenticator(address) => {
                    open_authenticator(address.expose(), window.window().mtm());
                    continue;
                }
                Hint::Picture(account) => {
                    let goal = pick::Goal::Portrait(account);
                    self.pick(&window, pick::Origin::Photos, goal, 1);
                    continue;
                }
                Hint::Files(account, goes, from) => {
                    let from = match from {
                        drive::Way::Photos => pick::Origin::Photos,
                        drive::Way::Camera => pick::Origin::Camera,
                        drive::Way::Any | drive::Way::Documents => pick::Origin::Documents,
                    };
                    choose(&Goal::Drive(account, goes), from, 0);
                    continue;
                }
                Hint::Open(address) => {
                    open_page(&address, window.window().mtm());
                    continue;
                }
                Hint::Choose(account, card, source) => {
                    let from = match source {
                        Source::Photos => pick::Origin::Photos,
                        Source::Files => pick::Origin::Documents,
                    };
                    choose(&Goal::Card(account, card), from, 0);
                    continue;
                }
                Hint::Microphone => {
                    sound::ask(microphone);
                    continue;
                }
                Hint::Camera => {
                    camera::ask(filming);
                    continue;
                }
                Hint::TakeSound => {
                    let has = sound::take_back();
                    self::sound(if has {
                        Sound::Returned
                    } else {
                        Sound::Interrupted
                    });
                    continue;
                }
                Hint::Float => {
                    if let Some(screen) = window.call() {
                        screen.float();
                    }
                    continue;
                }
                Hint::Cue(cue, volume) => {
                    sound::play(cue, volume);
                    continue;
                }
                Hint::Tick => {
                    let mtm = window.window().mtm();
                    UISelectionFeedbackGenerator::new(mtm).selectionChanged();
                    continue;
                }
                Hint::Store => {
                    open_page(STORE, window.window().mtm());
                    continue;
                }
                Hint::Save {
                    account,
                    file,
                    name,
                    ..
                } => {
                    self.save(account, &file, name);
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

    /// The app isn't in front any more, or is again. If somebody hides it in the app switcher,
    /// a cover lies over it meanwhile.
    pub fn hides(&self, hides: bool) {
        let Some(window) = self.window.borrow().clone() else {
            return;
        };
        if hides {
            self.cover(&window);
        } else {
            window.uncover();
            if let Some(call) = window.call() {
                call.say_notice();
            }
        }
    }

    /// Whatever lay over the app is gone, such as a phone call that never took all of the screen.
    pub fn is_in_front(&self) {
        self.hides(false);
        self.run(|client, _| {
            client.take_sound_back();
            vec![]
        });
    }

    /// iOS takes the picture for the app switcher now.
    pub fn hides_in_background(&self) {
        if let Some(window) = self.window.borrow().clone() {
            self.cover(&window);
        }
    }

    fn cover(&self, window: &Window) {
        let hides = self.client.borrow().hides_itself();
        if !hides {
            return;
        }
        window.cover();
        // Nobody can read there now that somebody writes down what is said.
        if let Some(call) = window.call() {
            call.say_notice();
            self.run(|_, _| vec![]);
        }
    }

    /// Somebody is about to see the app. Until then, what was open before is left alone.
    pub fn comes(&self) {
        let mut client = self.client.borrow_mut();
        self.note.borrow_mut().try_now(&mut client);
    }

    pub fn shown(&self, shown: bool) {
        if shown {
            self.comes();
        } else {
            let window = self.window.borrow().clone();
            if let Some(window) = window {
                window.leave();
                if let Some(typed) = window.typed() {
                    self.client.borrow_mut().remember(&typed);
                }
            }
        }
        // It wakes the app once the last word is on the disk.
        self.stores.borrow().watch(!shown);
        self.run(|client, now| client.shown(shown, now));
        if shown {
            self.past.look();
            // All of these can be others since someone last looked.
            self.notices.comes();
            self.run(|client, now| {
                client.use_zone(shared::zone_name(), shared::offset);
                client.use_region(&shared::region());
                let mut todo = client.zone(shared::zone(), now);
                todo.extend(self.notices.take_over(client, now));
                todo
            });
            notices::look();
            call::returns();
            self.rest.end();
            if self.rest.is_paused.take() {
                self.run(|client, now| client.go_on(now));
            }
            self.tell_limits();
        } else if (self.client.borrow().is_busy() || self.stores.borrow().is_busy())
            && let Some(mtm) = MainThreadMarker::new()
        {
            self.rest.begin(mtm);
        }
    }

    /// The search fills its index in the background only if the phone can spare it.
    fn tell_limits(&self) {
        let (metered, saving) = (self.metered.get(), is_saving());
        self.run(|client, now| client.limits(metered, saving, now));
    }
}
