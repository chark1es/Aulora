//! The files that messages and cards carry: showing them, and adding new ones.
//! This file is all that the first screen has of it. What draws attachments, what
//! uploads them and what shows a PDF are parts, which come when somebody needs them.
#![cfg(target_family = "wasm")]
mod care;
mod clean;
mod folder;
mod pages;
mod picture;
mod shown;
mod sums;
mod tray;

pub use folder::{PickFolder, draw as draw_folder, drop_files};
pub use pages::{draw as draw_pages, pages};
pub use shown::draw as draw_shown;
pub use tray::draw as draw_tray;

use aulora_api::{
    Id,
    attachments::{Attachment, Place},
};
use aulora_web_shell::{Part, Shell, piece};
use aulora_web_ui::{follow, fresh_id};
use futures_channel::oneshot;
use leptos::{
    prelude::*,
    task::{spawn_local, tick},
};
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    sync::atomic::{AtomicU32, Ordering},
};
use wasm_bindgen::JsCast;
use web_sys::{
    ClipboardEvent, DataTransfer, DragEvent, File, FileList, HtmlAnchorElement, HtmlElement,
    HtmlInputElement,
};

#[derive(Clone, Copy)]
pub struct Parts {
    /// Draws attachments: [`draw_shown`].
    pub shown: Part,
    /// Uploads new ones: [`draw_tray`].
    pub tray: Part,
    /// Brings a whole folder to the server: [`draw_folder`].
    pub folder: Part,
    /// Shows the pages of a PDF: [`draw_pages`].
    pub pages: Part,
}

/// What the server said about an attachment, and when.
#[derive(Clone, Debug, PartialEq)]
struct Found {
    at: u64,
    /// `None` if it is gone, or not for this person.
    file: Option<Attachment>,
}

/// The page has one. Attachments of many messages are asked for together.
#[derive(Clone, Copy)]
struct Known {
    shell: Shell,
    parts: Parts,
    found: RwSignal<BTreeMap<Id, Found>>,
    wanted: StoredValue<BTreeSet<Id>>,
    asking: StoredValue<bool>,
}

thread_local! {
    static KNOWN: Cell<Option<Known>> = const { Cell::new(None) };
}

fn known() -> Known {
    KNOWN.get().expect("begin ran first")
}

/// Once, before anything is drawn.
pub fn begin(shell: Shell, parts: Parts) {
    let known = Known {
        shell,
        parts,
        found: RwSignal::new(BTreeMap::new()),
        wanted: StoredValue::new(BTreeSet::new()),
        asking: StoredValue::new(false),
    };
    KNOWN.set(Some(known));
    let user = shell.account();
    let forget = move || {
        known.found.set(BTreeMap::new());
        known.wanted.set_value(BTreeSet::new());
    };
    follow(move || user.get(), forget);
    // A file that misses its place would open instead of this page.
    for name in ["dragover", "drop"] {
        let _ = window_event_listener_untyped(name, |event| {
            if has_files(event.unchecked_ref::<DragEvent>()) {
                event.prevent_default();
            }
        });
    }
}

fn has_files(event: &DragEvent) -> bool {
    let data = event.data_transfer();
    data.is_some_and(|data| data.types().includes(&"Files".into(), 0))
}

/// What the part that draws attachments has to draw.
#[derive(Clone, Copy)]
struct Shown {
    ids: Signal<Vec<Id>>,
    /// Takes one away. Without it, nobody can.
    remove: Option<Callback<Id>>,
}

/// Draws these attachments, in this order.
pub fn attached(ids: Signal<Vec<Id>>, remove: Option<Callback<Id>>) -> AnyView {
    let known = known();
    provide_context(Shown { ids, remove });
    piece(known.shell, known.parts.shown, "attached")
}

/// What happens to the place and the camera that a photo, a film or a voice can
/// name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Care {
    /// They never leave, as in messages and on cards.
    #[default]
    Clean,
    /// The file stays as it is, because nobody else can open it.
    Keep,
    /// The person decides, because others can open it.
    Ask,
    /// For a person's picture and the logo, which everybody sees. Only what every
    /// browser shows is taken, up to 4 MB. What can't be cleaned is refused, and
    /// nobody can send it all the same.
    Picture,
}

/// For [`Pick`]: what [`Care::Picture`] takes.
pub const PICTURES: &str = "image/png,image/jpeg,image/gif,image/webp,image/avif";

/// A file as somebody has just picked it.
struct Fresh {
    file: File,
    about: String,
    care: Care,
}

enum Picking {
    File(Fresh),
    Folder(folder::Whole),
    /// A folder that was dropped, which nobody can read this way.
    Dropped,
}

/// A file that the server has now, for whoever adds it to something.
#[derive(Debug)]
pub struct Arrived {
    pub id: Id,
    /// As it was called where it was picked.
    pub name: String,
    /// What [`Tray::about`] said when the button was pressed, or when it was dropped or pasted.
    pub about: String,
    /// What [`Tray::care`] said then.
    pub care: Care,
    /// For one of a whole folder: the folder waits to hear whether it was added, or why not.
    /// Whoever adds it says nothing by itself then.
    pub made: Option<oneshot::Sender<Result<(), String>>>,
}

/// What someone adds to one message or card. It lives as long as its view.
#[derive(Clone, Copy)]
pub struct Tray {
    place: StoredValue<Place>,
    most: usize,
    /// Gets each file as soon as it has arrived, and it leaves the tray. Without
    /// it, all of them stay until [`Tray::take`].
    each: Option<Callback<Arrived>>,
    /// Whatever its view has to remember about a file from when it was picked,
    /// such as the list that was open. It can be another one when it arrives.
    pub about: StoredValue<String>,
    /// What it said when the button for picking was pressed. The dialog of the browser can
    /// stay open for long, and what the person saw then is what counts.
    pressed: StoredValue<Option<String>>,
    /// Counts for the files that are picked from now on.
    pub care: StoredValue<Care>,
    /// Picked, and not taken by the part yet.
    picked: StoredValue<Vec<Picking>, LocalStorage>,
    news: RwSignal<u32>,
    /// Those that are in the tray now, and whether they have arrived.
    held: RwSignal<Vec<Held>>,
    /// How many are already where the tray's files go, and count for the most of them too.
    pub there: StoredValue<usize>,
    problem: RwSignal<Option<String>>,
    /// What Escape does in a question about a file.
    pub leave: StoredValue<Option<Callback<()>>>,
    /// The ID of its list in the page.
    list: StoredValue<String>,
    number: u32,
    /// Everything here belongs to it, so a tray lives until its view or
    /// [`Tray::end`] ends it.
    owner: StoredValue<Owner>,
    /// What uploads, from the first drawing on. The tray can be drawn elsewhere later.
    desk: StoredValue<Option<tray::Desk>, LocalStorage>,
}

#[derive(Clone, Debug, PartialEq)]
struct Held {
    number: u32,
    /// Once the server has all of it.
    done: Option<Id>,
    /// It can't arrive any more.
    failed: bool,
    /// It can say where it was taken, and only the person can decide.
    asks: bool,
}

/// How far the files of a tray are.
#[derive(Clone, Debug, PartialEq)]
pub enum Load {
    /// These can be sent. There can be none.
    Ready(Vec<Id>),
    Coming,
    /// One of them waits for an answer of the person: see
    /// [`Tray::focus_question`].
    Asking,
    /// One of them can't arrive, and has to be removed first.
    Stuck,
}

impl Tray {
    /// It belongs to the view that is being built.
    pub fn new(place: Place, most: usize, each: Option<Callback<Arrived>>) -> Self {
        let owner = Owner::current()
            .expect("a view that is being built")
            .child();
        let own = owner.clone();
        owner.with(|| Self::make(own, place, most, each))
    }

    fn make(owner: Owner, place: Place, most: usize, each: Option<Callback<Arrived>>) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let tray = Self {
            place: StoredValue::new(place),
            most,
            each,
            about: StoredValue::new(String::new()),
            pressed: StoredValue::new(None),
            care: StoredValue::new(Care::default()),
            picked: StoredValue::new_local(vec![]),
            news: RwSignal::new(0),
            held: RwSignal::new(vec![]),
            there: StoredValue::new(0),
            problem: RwSignal::new(None),
            leave: StoredValue::new(None),
            list: StoredValue::new(fresh_id("tray")),
            number: NEXT.fetch_add(1, Ordering::Relaxed),
            owner: StoredValue::new(owner),
            desk: StoredValue::new_local(None),
        };
        // A browser keeps no file over a reload, also not one that the part which
        // uploads hasn't taken yet.
        known()
            .shell
            .protect(Signal::derive(move || !tray.is_empty()));
        tray
    }

    /// Also counts what was picked and isn't held yet.
    pub fn is_empty(&self) -> bool {
        self.news.track();
        self.held.with(Vec::is_empty) && self.picked.with_value(Vec::is_empty)
    }

    pub fn load(&self) -> Load {
        self.news.track();
        self.held.with(|held| {
            if held.iter().any(|one| one.failed) {
                return Load::Stuck;
            }
            if held.iter().any(|one| one.asks) {
                return Load::Asking;
            }
            let done: Option<Vec<Id>> = held.iter().map(|one| one.done.clone()).collect();
            // What was just picked isn't held yet.
            match done.filter(|_| self.picked.with_value(Vec::is_empty)) {
                Some(done) => Load::Ready(done),
                None => Load::Coming,
            }
        })
    }

    /// Forgets the files, because a message has taken them.
    pub fn take(&self) {
        self.held.set(vec![]);
        self.problem.set(None);
    }

    /// No other tray of this page has it.
    pub fn number(&self) -> u32 {
        self.number
    }

    /// Makes something that lives as long as this tray.
    pub fn within<T>(&self, work: impl FnOnce() -> T) -> T {
        self.owner.get_value().with(work)
    }

    /// Gives up what is on its way. Nothing may use the tray after that.
    pub fn end(&self) {
        if let Some(owner) = self.owner.try_get_value() {
            owner.cleanup();
        }
    }

    /// How many files wait for an answer of the person.
    pub fn questions(&self) -> usize {
        self.held
            .with(|held| held.iter().filter(|one| one.asks).count())
    }

    /// Leads to the first question about a file. The tray can still be on its way to
    /// another place in the page.
    pub fn focus_question(&self) {
        let place = self.list.with_value(|list| format!("#{list} .question"));
        spawn_local(async move {
            for _ in 0..10 {
                tick().await;
                let found = document().query_selector(&place).ok().flatten();
                if let Some(found) = found.and_then(|one| one.dyn_into::<HtmlElement>().ok()) {
                    let _ = found.focus();
                    return;
                }
            }
        });
    }

    /// For the field that opens the dialog of the browser.
    fn chosen(&self, files: Option<FileList>) {
        let pressed = self.pressed.try_update_value(Option::take).flatten();
        self.add_for(files, pressed);
    }

    fn add(&self, files: Option<FileList>) -> bool {
        self.add_for(files, None)
    }

    fn add_for(&self, files: Option<FileList>, about: Option<String>) -> bool {
        let Some(files) = files.filter(|files| files.length() > 0) else {
            return false;
        };
        let about = about.unwrap_or_else(|| self.about.get_value());
        // Not from when the button was pressed: somebody can have shared the file since.
        let care = self.care.get_value();
        self.picked.update_value(|picked| {
            let files = (0..files.length()).filter_map(|at| files.get(at));
            picked.extend(files.map(|file| {
                Picking::File(Fresh {
                    file,
                    about: about.clone(),
                    care,
                })
            }));
        });
        self.news.update(|n| *n = n.wrapping_add(1));
        true
    }

    fn put(&self, one: Picking) {
        self.picked.try_update_value(|picked| picked.push(one));
        self.news.try_update(|n| *n = n.wrapping_add(1));
    }

    fn data(&self, data: Option<DataTransfer>) -> bool {
        data.is_some_and(|data| self.add(data.files()))
    }

    /// For `on:paste`. Text goes its own way.
    pub fn pasted(&self, event: &ClipboardEvent) {
        if self.data(event.clipboard_data()) {
            event.prevent_default();
        }
    }

    /// For `on:drop`.
    pub fn dropped(&self, event: &DragEvent) {
        if self.data(event.data_transfer()) {
            event.prevent_default();
        }
    }

    /// The files and how far they are. Nothing while there are none.
    pub fn draw(self) -> AnyView {
        let used = Memo::new(move |_| self.news.get() > 0);
        (move || {
            used.get().then(|| {
                let known = known();
                provide_context(self);
                piece(known.shell, known.parts.tray, "tray")
            })
        })
        .into_any()
    }
}

/// Opens the dialog of the browser. It has to be a real field for that.
#[component]
pub fn Pick(
    tray: Tray,
    #[prop(default = "Attach files")] label: &'static str,
    #[prop(default = true)] many: bool,
    /// What the browser offers first. People can still pick something else.
    #[prop(optional)]
    accept: &'static str,
) -> impl IntoView {
    view! {
        <label class="button pick">
            <span>{label}</span>
            <input
                type="file"
                multiple=many
                accept=(!accept.is_empty()).then_some(accept)
                on:click=move |_| tray.pressed.set_value(Some(tray.about.get_value()))
                on:change=move |event| {
                    let field: HtmlInputElement = event_target(&event);
                    tray.chosen(field.files());
                    // The same file can be picked again.
                    field.set_value("");
                }
            />
        </label>
    }
}

/// Has the browser save what is at an address of the server.
pub fn save(address: &str, name: &str) {
    let link = document().create_element("a").ok();
    let link = link.and_then(|link| link.dyn_into::<HtmlAnchorElement>().ok());
    if let Some(link) = link {
        link.set_href(address);
        link.set_download(name);
        link.click();
    }
}

/// `2.4 MB`, as file managers write it.
pub fn size_text(bytes: u64) -> String {
    let mut unit = 1;
    for name in ["kB", "MB", "GB"] {
        unit *= 1000;
        if bytes < unit * 1000 || name == "GB" {
            let tenths = bytes / (unit / 10);
            return match tenths {
                // One place is enough, and none for larger numbers.
                0..100 => format!("{}.{} {name}", tenths / 10, tenths % 10),
                _ => format!("{} {name}", tenths / 10),
            };
        }
    }
    String::new()
}
