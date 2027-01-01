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
/// How long after a try that failed there is another one.
const AGAIN: Duration = Duration::from_secs(5);
const UNKEPT: &str = "This computer can’t save your note right now. Make some room on it, or what you \
    have written is lost once Aulora closes.";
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
    /// What the store has of the notes, once it has said so.
    kept: Option<String>,
    /// What it was given last, until it says how that went.
    sent: Option<String>,
    /// Counts what it was given.
    writes: u64,
    /// Until the store has said what an earlier start left there, nothing is written to it.
    is_open: bool,
    /// Asks the store again after it couldn't do something.
    again: Option<Task<()>>,
    /// This itself, while a note is written that the store doesn't have. So it stays until then,
    /// also after the last view has gone.
    holds: Option<Entity<Self>>,
    notice: Option<SharedString>,
    wake: Option<Task<()>>,
    _hears: [Subscription; 3],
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

/// Whether the store has exactly this text as the note about this person that nobody has saved. Not if
/// it can't be read, and not if the same words are anywhere else.
pub fn has_note(store: &Store, stream: &str, about: &Id, text: &str) -> bool {
    let kept = store.long_draft(stream, SLOT);
    kept.is_ok_and(|kept| aulora_people::keeps_note(&kept, about, text))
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
                    this.again = None;
                    this.holds = None;
                    this.faces.clear(cx);
                    // The store has the notes of somebody who only has to sign in again, and the app
                    // has taken those that it couldn't keep.
                    if !this.access.is_lapsed(cx) {
                        let words = people.leave();
                        aulora_feature::rescue(this.access.number(), words, cx);
                    }
                }
                // The logo can be another one.
                this.load_faces(cx);
                cx.notify();
            }),
            // One more try for what the store couldn't take. The app waits for it.
            access.on_rest(cx, |this, cx| this.keep_notes(cx)),
        ];
        let is_there = access.workspace(cx).is_some();
        let this = Self {
            people: is_there.then(|| People::new(access.number())),
            access,
            faces: Faces::default(),
            shown: BTreeMap::new(),
            is_inside: false,
            kept: None,
            sent: None,
            writes: 0,
            is_open: false,
            again: None,
            holds: None,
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
        let found = self
            .access
            .store(move |store| store.long_draft(&stream, SLOT).ok(), cx);
        cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                // It can't say so now. If it counted as empty, the next note would replace it.
                if matches!(found, Some(None)) {
                    if this.people().is_some_and(|people| people.keep().is_some()) {
                        this.warn(cx);
                        this.holds = Some(cx.entity());
                    }
                    this.try_again(cx, |this, cx| this.open_notes(cx));
                    return;
                }
                this.is_open = true;
                let text = found.flatten().unwrap_or_default();
                if let Some(people) = this.people.as_mut().filter(|_| !text.is_empty()) {
                    people.restore(&text);
                }
                this.kept = Some(text);
                // The server can have said already that this person isn't in the workspace any
                // more. Then nothing of this stays.
                this.follow(cx, People::tick);
            });
        })
        .detach();
    }

    /// Writes the notes that aren't saved into the store, if they are others than before.
    fn keep_notes(&mut self, cx: &mut Context<Self>) {
        let Some(people) = &self.people else {
            return;
        };
        let text = people.keep().unwrap_or_default();
        if !self.is_open {
            // Older notes can be there, and nobody can read them yet. So these are only here, and
            // stay for as long as that is so.
            self.holds = (!text.is_empty()).then(|| cx.entity());
            return;
        }
        if self.sent.as_ref().or(self.kept.as_ref()) == Some(&text) {
            if self.sent.is_none() {
                self.holds = None;
            }
            return;
        }
        let Some(stream) = self.stream(cx) else {
            return;
        };
        self.writes += 1;
        self.sent = Some(text.clone());
        // Nobody knows which one it has until it answers.
        self.kept = None;
        self.holds = Some(cx.entity());
        let number = self.writes;
        let write = move |store: &mut Store| store.save_long_draft(&stream, SLOT, &text).is_ok();
        let written = self.access.store(write, cx);
        cx.spawn(async move |this, cx| {
            let is_saved = written.await;
            let _ = this.update(cx, |this, cx| this.is_written(number, is_saved, cx));
        })
        .detach();
    }

    /// The store has these notes now, or couldn't take them. Nothing if there is no store.
    fn is_written(&mut self, number: u64, is_saved: Option<bool>, cx: &mut Context<Self>) {
        // Something newer is on its way.
        if number != self.writes {
            return;
        }
        let text = self.sent.take();
        match is_saved {
            Some(true) => {
                self.kept = text;
                self.holds = None;
                if self.notice.as_deref() == Some(UNKEPT) {
                    self.notice = None;
                    cx.notify();
                }
            }
            Some(false) => {
                self.warn(cx);
                self.try_again(cx, Self::keep_notes);
            }
            None => self.holds = None,
        }
    }

    /// Whatever else went wrong stays. This comes again for as long as it is so.
    fn warn(&mut self, cx: &mut Context<Self>) {
        if self.notice.is_none() {
            self.notice = Some(UNKEPT.into());
            cx.notify();
        }
    }

    fn try_again(
        &mut self,
        cx: &mut Context<Self>,
        what: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        self.again = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(AGAIN).await;
            let _ = this.update(cx, what);
        }));
    }

    /// Stands for the notes that the store hasn't confirmed, for whatever reason. Another number
    /// after each change.
    pub(crate) fn unwritten_mark(&self) -> Option<u64> {
        let text = self.people()?.keep()?;
        (self.kept.as_ref() != Some(&text)).then(|| {
            let mut mark = DefaultHasher::new();
            text.hash(&mut mark);
            mark.finish()
        })
    }

    /// These notes, each with whom it is about, for copying.
    pub(crate) fn unwritten_notes(&self) -> Vec<(Id, String)> {
        let people = self.people().filter(|_| self.unwritten_mark().is_some());
        let all = people.into_iter().flat_map(People::unsaved_notes);
        all.map(|(about, text)| (about.clone(), text.to_owned()))
            .collect()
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
                    aulora_feature::rescue(self.access.number(), words.clone(), cx);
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
