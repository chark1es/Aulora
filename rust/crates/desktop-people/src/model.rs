//! What all tabs and windows of one account share: its people, run on the account that the app
//! gives.

use std::{
    collections::{BTreeMap, BTreeSet},
    hash::{DefaultHasher, Hash, Hasher},
    time::Duration,
};

use aulora_account::{Accounts, Now, Standing, Told};
use aulora_api::Id;
use aulora_api_client::News;
use aulora_feature::Access;
use aulora_people::{People, Say, Step};
use aulora_storage::Store;
use aulora_tokens::Palette;
use gpui::{App, Context, Entity, EntityId, EventEmitter, Rgba, SharedString, Subscription, Task};

use crate::{faces::Faces, parts::color_of};

/// Where the store has the notes that nobody saved.
const SLOT: &str = "people.notes";
/// What the tabs of an account share it under.
pub(crate) const SHARED: &str = "people";

pub struct Model {
    pub(crate) access: Access,
    /// Nothing once nobody is signed in there any more.
    people: Option<People>,
    pub(crate) faces: Faces,
    /// Whom views outside of this crate show now.
    shown: BTreeMap<EntityId, Vec<Id>>,
    /// Whether this person was in the workspace at the last look.
    is_inside: bool,
    /// What the store has of the notes.
    kept: Option<String>,
    /// Until the store has said what an earlier start left there, nothing is written to it.
    is_open: bool,
    notice: Option<SharedString>,
    wake: Option<Task<()>>,
    _hears: [Subscription; 2],
}

impl EventEmitter<Say> for Model {}

/// Whether the store has notes about people that nobody has saved. `stream` is that of the
/// person who wrote them.
///
/// # Errors
///
/// The store can't be read. Then there can be some.
pub fn has_unsaved(store: &Store, stream: &str) -> aulora_storage::Result<bool> {
    Ok(!store.draft(stream, SLOT)?.text.is_empty())
}

fn read(store: &Store, stream: &str) -> Option<(u64, String)> {
    let draft = store.draft(stream, SLOT).ok()?;
    Some((draft.revision, draft.text))
}

impl Model {
    /// The one of this account.
    pub fn of(access: &Access, cx: &mut App) -> Entity<Self> {
        let own = access.clone();
        access.share(SHARED, cx, move |cx| Self::new(own, cx))
    }

    fn new(access: Access, cx: &mut Context<Self>) -> Self {
        let hears = [
            access.hear(cx, |this, told, cx| {
                if this.concerns(told) {
                    this.follow(cx, |people, accounts, now| people.told(accounts, told, now));
                    this.look_for_return(cx);
                }
            }),
            access.watch(cx, |this, cx| {
                if this.access.workspace(cx).is_none()
                    && let Some(people) = this.people.take()
                {
                    // Nothing of an account outlives it.
                    this.wake = None;
                    this.faces.clear(cx);
                    // The store has the notes of somebody who only has to sign in again.
                    if !this.access.is_lapsed(cx) {
                        let words = people.leave();
                        cx.defer(move |cx| crate::rescue(words, cx));
                    }
                }
                // The logo can be another one.
                this.load_faces(cx);
                cx.notify();
            }),
        ];
        let is_there = access.workspace(cx).is_some();
        let this = Self {
            people: is_there.then(|| People::new(access.number())),
            access,
            faces: Faces::default(),
            shown: BTreeMap::new(),
            is_inside: false,
            kept: None,
            is_open: false,
            notice: None,
            wake: None,
            _hears: hears,
        };
        this.open_notes(cx);
        this
    }

    /// Whether the people can have anything to do with it. Most of what an account hears is
    /// about conversations, and then no window has to draw again.
    fn concerns(&self, told: &Told) -> bool {
        let Told::News { news, .. } = told else {
            return matches!(told, Told::Answer { .. });
        };
        match news {
            News::Snapshot { stream, .. }
            | News::Event { stream, .. }
            | News::Closed { stream, .. } => {
                stream == "people" || stream == "workspace" || stream.starts_with("user:")
            }
            News::Done { .. } | News::Failed { .. } => {
                self.people.as_ref().is_some_and(People::is_busy)
            }
            News::Ready { .. } | News::Signal { .. } | News::Delayed { .. } => false,
            _ => true,
        }
    }

    fn stream(&self, cx: &App) -> Option<String> {
        let account = self.access.workspace(cx)?;
        Some(format!("user:{}", account.kept.user))
    }

    /// Takes the notes that an earlier start couldn't save.
    fn open_notes(&self, cx: &mut Context<Self>) {
        let Some(stream) = self.stream(cx) else {
            return;
        };
        let found = self.access.store(move |store| read(store, &stream), cx);
        cx.spawn(async move |this, cx| {
            let found = found.await.flatten();
            let _ = this.update(cx, |this, cx| {
                this.is_open = true;
                if let (Some((_, text)), Some(people)) = (found, &mut this.people) {
                    people.restore(&text);
                    this.kept = Some(text).filter(|text| !text.is_empty());
                }
                // The server can have said already that this person isn't in the workspace any
                // more. Then nothing of this stays.
                this.follow(cx, People::tick);
            });
        })
        .detach();
    }

    /// Writes the notes that aren't saved into the store, if they are others than before.
    fn keep_notes(&mut self, cx: &mut Context<Self>) {
        let Some(people) = self.people.as_ref().filter(|_| self.is_open) else {
            return;
        };
        let now = people.keep();
        if now == self.kept {
            return;
        }
        let Some(stream) = self.stream(cx) else {
            return;
        };
        self.kept.clone_from(&now);
        let text = now.unwrap_or_default();
        let write = move |store: &mut Store| {
            // Without the store, the notes last until the app ends.
            if let Some((revision, _)) = read(store, &stream) {
                let _ = store.save_draft(&stream, SLOT, revision, &text);
            }
        };
        self.access.store(write, cx).detach();
    }

    /// Stands for the notes about people that aren't saved. Another number after each change.
    pub(crate) fn unsaved_mark(&self) -> Option<u64> {
        let mut mark = DefaultHasher::new();
        self.people()?.keep()?.hash(&mut mark);
        Some(mark.finish())
    }

    /// Of the account that this belongs to. Whoever signs in again has another one.
    pub fn number(&self) -> u64 {
        self.access.number()
    }

    /// Nothing once the account is gone, and then nothing of it may be shown.
    pub fn people(&self) -> Option<&People> {
        self.people.as_ref()
    }

    /// The colour for someone's name, from their roles.
    pub fn color(&self, user: &Id, page: &Palette, cx: &App) -> Option<Rgba> {
        let person = self.people()?.person(user)?;
        let roles = self.access.workspace(cx)?.lists.roles();
        color_of(person, roles, page)
    }

    /// What was said last, until somebody does something else.
    pub fn notice(&self) -> Option<SharedString> {
        self.notice.clone()
    }

    /// Lets a view use them or change something, and does what comes of it.
    pub fn drive(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut People, &mut Accounts, Now) -> Step,
    ) {
        self.notice = None;
        self.follow(cx, call);
    }

    /// The same for something that needs no answer.
    pub(crate) fn change(&mut self, cx: &mut Context<Self>, call: impl FnOnce(&mut People)) {
        self.drive(cx, |people, accounts, now| {
            call(people);
            people.tick(accounts, now)
        });
    }

    fn follow(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce(&mut People, &mut Accounts, Now) -> Step,
    ) {
        let Some(people) = &mut self.people else {
            return;
        };
        let step = self.access.run(cx, |accounts, now| {
            let mut step = call(people, accounts, now);
            let dos = std::mem::take(&mut step.dos);
            (step, dos)
        });
        let Some(step) = step else { return };
        for say in step.says {
            match &say {
                Say::Tell(words) => self.notice = Some(words.clone().into()),
                Say::Lost(words) => {
                    let words = words.clone();
                    cx.defer(move |cx| crate::rescue(words, cx));
                }
                Say::Open(_) | Say::Saved(_) => {}
            }
            cx.emit(say);
        }
        self.wake = step.wake.map(|after| {
            cx.spawn(async move |this, cx| {
                let timer = cx.background_executor().timer(Duration::from_millis(after));
                timer.await;
                let _ = this.update(cx, |this, cx| this.follow(cx, People::tick));
            })
        });
        self.keep_notes(cx);
        self.load_faces(cx);
        cx.notify();
    }

    // Pictures and names beside what other views show.

    /// This view shows these people now, instead of those of its last call.
    pub fn look(&mut self, view: EntityId, users: Vec<Id>, cx: &mut Context<Self>) {
        if self.shown.get(&view) == Some(&users) {
            return;
        }
        self.shown.insert(view, users);
        self.show(cx);
    }

    /// The view is gone.
    pub fn look_away(&mut self, view: EntityId, cx: &mut Context<Self>) {
        if self.shown.remove(&view).is_some() {
            self.show(cx);
        }
    }

    /// Whoever loses the workspace loses everything about its people. If they come back, the
    /// views may be the same, and nobody else says whom they show.
    fn look_for_return(&mut self, cx: &mut Context<Self>) {
        let account = self.access.workspace(cx);
        let now = account.is_some_and(|it| it.lists.standing() == Standing::Member);
        if now && !self.is_inside {
            self.show(cx);
        }
        self.is_inside = now;
    }

    pub(crate) fn seen(&self) -> BTreeSet<Id> {
        self.shown.values().flatten().cloned().collect()
    }

    fn show(&mut self, cx: &mut Context<Self>) {
        let seen = self.seen();
        self.follow(cx, |people, accounts, now| people.show(accounts, seen, now));
    }
}
