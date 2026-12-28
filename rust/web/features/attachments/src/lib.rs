//! The files that messages and cards carry: showing them, and adding new ones.
//! This file is all that the first screen has of it. What draws attachments and
//! what uploads them are two parts, which come when somebody needs them.
#![cfg(target_family = "wasm")]
mod clean;
mod picture;
mod shown;
mod tray;

pub use shown::draw as draw_shown;
pub use tray::draw as draw_tray;

use aulora_api::{
    Id,
    attachments::{Attachment, Place},
};
use aulora_web_shell::{Part, Shell, piece};
use aulora_web_ui::fresh_id;
use leptos::prelude::*;
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
};
use wasm_bindgen::JsCast;
use web_sys::{
    ClipboardEvent, DataTransfer, DragEvent, File, FileList, HtmlElement, HtmlInputElement,
};

#[derive(Clone, Copy)]
pub struct Parts {
    /// Draws attachments: [`draw_shown`].
    pub shown: Part,
    /// Uploads new ones: [`draw_tray`].
    pub tray: Part,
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
    let user = Memo::new(move |_| user.get());
    Effect::new(move |_| {
        user.track();
        known.found.set(BTreeMap::new());
        known.wanted.set_value(BTreeSet::new());
    });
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

/// What someone adds to one message or card. It lives as long as its view.
#[derive(Clone, Copy)]
pub struct Tray {
    place: StoredValue<Place>,
    most: usize,
    /// Gets each file as soon as it has arrived, and it leaves the tray. Without
    /// it, all of them stay until [`Tray::take`].
    each: Option<Callback<Id>>,
    /// Picked, and not taken by the part yet.
    picked: StoredValue<Vec<File>, LocalStorage>,
    news: RwSignal<u32>,
    /// Those that are in the tray now, and whether they have arrived.
    held: RwSignal<Vec<Held>>,
    problem: RwSignal<Option<String>>,
    /// Someone has sent the message, and it leaves by itself once every file has
    /// arrived and every question is answered. Until then it stays where it is
    /// written, and can still be changed.
    pub wish: RwSignal<bool>,
    /// The ID of its list in the page.
    list: StoredValue<String>,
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
    pub fn new(place: Place, most: usize, each: Option<Callback<Id>>) -> Self {
        let tray = Self {
            place: StoredValue::new(place),
            most,
            each,
            picked: StoredValue::new_local(vec![]),
            news: RwSignal::new(0),
            held: RwSignal::new(vec![]),
            problem: RwSignal::new(None),
            wish: RwSignal::new(false),
            list: StoredValue::new(fresh_id("tray")),
        };
        // A browser keeps no file over a reload, also not one that the part which
        // uploads hasn't taken yet.
        known().shell.protect(Signal::derive(move || {
            tray.news.track();
            !tray.is_empty() || tray.picked.with_value(|picked| !picked.is_empty())
        }));
        tray
    }

    pub fn is_empty(&self) -> bool {
        self.held.with(Vec::is_empty)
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

    /// How many files wait for an answer of the person.
    pub fn questions(&self) -> usize {
        self.held
            .with(|held| held.iter().filter(|one| one.asks).count())
    }

    /// Leads to the first question about a file.
    pub fn focus_question(&self) {
        let place = self.list.with_value(|list| format!("#{list} .question"));
        request_animation_frame(move || {
            let found = document().query_selector(&place).ok().flatten();
            if let Some(found) = found.and_then(|one| one.dyn_into::<HtmlElement>().ok()) {
                let _ = found.focus();
            }
        });
    }

    fn add(&self, files: Option<FileList>) -> bool {
        let Some(files) = files.filter(|files| files.length() > 0) else {
            return false;
        };
        self.picked.update_value(|picked| {
            picked.extend((0..files.length()).filter_map(|at| files.get(at)));
        });
        self.news.update(|n| *n = n.wrapping_add(1));
        true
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
pub fn Pick(tray: Tray, #[prop(default = "Attach files")] label: &'static str) -> impl IntoView {
    view! {
        <label class="button pick">
            <span>{label}</span>
            <input
                type="file"
                multiple=true
                on:change=move |event| {
                    let field: HtmlInputElement = event_target(&event);
                    tray.add(field.files());
                    // The same file can be picked again.
                    field.set_value("");
                }
            />
        </label>
    }
}

/// `2.4 MB`, as file managers write it.
fn size_text(bytes: u64) -> String {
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
