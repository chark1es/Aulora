//! The library as this page has it, from its stream.
use crate::may_see;
use aulora_api::{
    Code, Id,
    notes::{
        FolderChange, GetNote, Library, ListNotes, NoteChange, NoteSummary, TagChange, UpdateNote,
    },
    read,
};
use aulora_client_notes::{Order, Rights, Shelves};
use aulora_web_client::{StreamUpdate, Subscription};
use aulora_web_shell::Shell;
use aulora_web_ui::set_back;
use aulora_web_workspace::workspace;
use leptos::{prelude::*, task::spawn_local};

/// The name of the setting that says what comes first in every list.
const ORDER: &str = "notes.order";
/// The choices, by what stands for them in the page and in the store.
pub const ORDERS: [(Order, &str, &str); 3] = [
    (Order::Updated, "updated", "Recently updated"),
    (Order::Created, "created", "Recently created"),
    (Order::Title, "title", "Title (A–Z)"),
];

/// How often others may be quicker before someone is told so.
pub const TRIES: usize = 5;
pub const TOO_BUSY: &str = "Others are changing this note right now. Try again.";

/// It lives as long as its view.
#[derive(Clone, Copy)]
pub struct Shelf {
    pub shell: Shell,
    shelves: RwSignal<Option<Shelves>>,
    /// Notes aren't for this person, or not any more.
    pub closed: RwSignal<bool>,
    /// Which snapshot the pages belong to that are still coming.
    round: StoredValue<u32>,
    subscription: StoredValue<Option<Subscription>, LocalStorage>,
}

impl Shelf {
    pub fn new(shell: Shell) -> Self {
        let shelf = Self {
            shell,
            shelves: RwSignal::new(None),
            closed: RwSignal::new(false),
            round: StoredValue::new(0),
            subscription: StoredValue::new_local(None),
        };
        shelf.follow();
        // The server has ended the stream for good. Whoever may see the notes again asks anew.
        Effect::new(move |before: Option<()>| {
            let may = may_see();
            if before.is_some() && may && shelf.closed.get_untracked() {
                shelf.follow();
            }
        });
        on_cleanup(move || {
            shelf.subscription.try_set_value(None);
        });
        shelf
    }

    fn follow(&self) {
        let shelf = *self;
        let live = self.shell.live();
        let subscription = live.subscribe("notes", move |update| shelf.hear(update));
        self.subscription.set_value(Some(subscription));
    }

    fn hear(&self, update: &StreamUpdate) {
        // A listener can be called once more after its view is gone.
        if self.shelves.is_disposed() {
            return;
        }
        match update {
            StreamUpdate::Snapshot { data, .. } => {
                if let Some(found) = read::<Library>(data) {
                    self.shelves.set(Some(Shelves::new(found)));
                    if self.closed.get_untracked() {
                        self.closed.set(false);
                    }
                    self.load_rest();
                }
            }
            StreamUpdate::Event {
                kind,
                data: Some(data),
                ..
            } => match kind.as_str() {
                "note" => {
                    if let Some(change) = read::<NoteChange>(data) {
                        self.update(|shelves| shelves.note_changed(change));
                    }
                }
                "folder" => {
                    if let Some(change) = read::<FolderChange>(data) {
                        self.update(|shelves| shelves.folder_changed(change));
                    }
                }
                "tag" => {
                    if let Some(change) = read::<TagChange>(data) {
                        self.update(|shelves| shelves.tag_changed(change));
                    }
                }
                _ => {}
            },
            StreamUpdate::Closed(_) => {
                // No page that is still coming belongs to anything.
                self.round.update_value(|round| *round += 1);
                self.closed.set(true);
                self.shelves.set(None);
            }
            _ => {}
        }
    }

    fn update(&self, change: impl FnOnce(&mut Shelves)) {
        self.shelves.update(|shelves| {
            if let Some(shelves) = shelves {
                change(shelves);
            }
        });
    }

    /// The first message has room for some notes only.
    fn load_rest(&self) {
        self.round.update_value(|round| *round += 1);
        let (shelf, round) = (*self, self.round.get_value());
        spawn_local(async move {
            loop {
                let next = shelf
                    .shelves
                    .try_with_untracked(|shelves| shelves.as_ref()?.next().cloned());
                let Some(before) = next.flatten() else {
                    return;
                };
                let question = ListNotes {
                    before: Some(before),
                };
                let page = shelf.shell.http().ask(&question).await;
                if shelf.round.try_get_value() != Some(round) {
                    return;
                }
                match page {
                    Ok(page) => shelf.update(|shelves| shelves.add(page)),
                    Err(failure) if failure.code == Code::Unavailable => {
                        aulora_web_shell::pause(std::time::Duration::from_secs(5)).await;
                    }
                    Err(_) => return,
                }
            }
        });
    }

    /// Reads the library. Tracks it. `None` until it is here.
    pub fn read<T>(&self, read: impl FnOnce(&Shelves) -> T) -> Option<T> {
        self.shelves.with(|shelves| shelves.as_ref().map(read))
    }

    /// What this account chose in this browser.
    pub fn order(&self) -> Order {
        let kept = self.shell.local().and_then(|local| {
            let text = local.with(|store| store.setting(ORDER));
            text.ok().flatten()
        });
        let mut all = ORDERS.into_iter();
        let found = all.find(|(_, name, _)| kept.as_deref() == Some(*name));
        found.map(|(order, ..)| order).unwrap_or_default()
    }

    pub fn keep_order(&self, name: &str) {
        if let Some(local) = self.shell.local() {
            // Without it, the next visit begins with the usual one. The shell says when nothing
            // can be stored.
            let _ = local.with(|store| store.save_setting(ORDER, name));
        }
    }

    pub fn note(&self, id: &Id) -> Option<NoteSummary> {
        self.read(|shelves| shelves.note(id).cloned()).flatten()
    }

    /// Asks the shared rules about this moment.
    pub fn may(&self, ask: impl FnOnce(Rights<'_>) -> bool) -> bool {
        let Some(me) = workspace().me().get() else {
            return false;
        };
        let now = self.shell.live().server_time();
        ask(Rights { me: &me, now })
    }

    /// Files a note elsewhere or gives it other tags, also while somebody
    /// writes in it: that doesn't concern its text.
    pub fn file(&self, note: &NoteSummary, fill: impl Fn(&NoteSummary, &mut UpdateNote) + 'static) {
        let (shell, mut now) = (self.shell, note.clone());
        spawn_local(async move {
            for _ in 0..TRIES {
                let mut command = UpdateNote::new(now.id.clone(), now.revision);
                fill(&now, &mut command);
                let failure = match shell.live().run(&command).await {
                    Ok(_) => return,
                    Err(failure) => failure,
                };
                let question = GetNote {
                    note: now.id.clone(),
                };
                let found = if failure.code == Code::Conflict {
                    shell.http().ask(&question).await.ok()
                } else {
                    None
                };
                match found.filter(|found| found.summary.revision != now.revision) {
                    Some(found) => now = found.summary,
                    None => {
                        set_back();
                        shell.tell(failure.message);
                        return;
                    }
                }
            }
            set_back();
            shell.tell(TOO_BUSY);
        });
    }
}
