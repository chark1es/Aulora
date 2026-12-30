//! `aulora-people` for every account that is signed in, and the words on its screens.

use std::collections::{BTreeMap, BTreeSet};

use aulora_account::{Account, Accounts, Now, Once, Told};
use aulora_api::{Id, access::MemberChange};
use aulora_api_client::News;
use aulora_client_chat::merge::both;
use aulora_people::{Choosing, Of, People, Say, Step};
use serde::{Deserialize, Serialize};

use super::{Act, Pane, Text, action};
use crate::{
    channels::{Creating, Making, Stage, TOO_OLD},
    chat::Room,
    input::Held,
    keeping::{Keeper, What},
    paper::{self, At, Paper, Typing},
    sections::{Outcome, Part, is_outside},
    view::Button,
};

pub(crate) const SLOT: &str = "people";
const FIRST: &str =
    "What you made before had no answer yet, so it goes first. Press again after that.";
const OTHERS: &str = "You changed this note on another device since you began. Choose which one to \
    keep.";

/// What the store has of the words on these screens.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// From [`People::keep`].
    notes: Option<String>,
    /// Why someone is about to be banned, by who that is.
    reasons: BTreeMap<Id, String>,
    /// A channel that isn't made yet.
    making: Making,
    /// One that may be.
    creating: Option<Creating>,
}

/// What the screens of one account need now.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Wanted {
    pub lists: BTreeSet<Of>,
    pub notes: BTreeSet<Id>,
    /// People outside of those lists.
    pub people: BTreeSet<Id>,
}

pub(crate) struct Desk {
    pub people: People,
    pub choosing: Choosing,
    pub reasons: BTreeMap<Id, String>,
    pub making: Making,
    /// What makes a channel or a category now, or may have made it.
    pub creating: Option<Creating>,
    wanted: Wanted,
    wake: Option<u64>,
    held: BTreeMap<(Text, usize), Held>,
    keeper: Keeper,
}

/// It is only there until the conversation is.
fn is_choosing(pane: &crate::Pane) -> bool {
    matches!(pane, crate::Pane::People(Pane::New))
}

impl Desk {
    fn new(account: &Account) -> Self {
        Self {
            people: People::new(account.number),
            choosing: Choosing::default(),
            reasons: BTreeMap::new(),
            making: Making::default(),
            creating: None,
            wanted: Wanted::default(),
            wake: None,
            held: BTreeMap::new(),
            keeper: Keeper::new(account, SLOT),
        }
    }

    /// Nothing if nobody has written anything.
    fn words(&self) -> String {
        let kept = Kept {
            notes: self.people.keep(),
            reasons: self.reasons.clone(),
            making: self.making.clone(),
            creating: self.creating.clone(),
        };
        let has_none = kept.notes.is_none() && kept.reasons.is_empty() && kept.creating.is_none();
        if has_none && kept.making == Making::default() {
            return String::new();
        }
        serde_json::to_string(&kept).unwrap_or_default()
    }

    /// Makes a channel or a category, once the store has it. If nobody knows what became of the
    /// last one, that goes again instead. Nothing while one is on its way.
    pub fn create(&mut self, once: Once) -> Outcome {
        let mut out = Outcome::default();
        if let Some(creating) = &mut self.creating {
            let is_like = creating.once.is_like(&once);
            if !is_like {
                out.tells.push(FIRST.to_owned());
            }
            if creating.stage == Stage::Unclear {
                (creating.stage, creating.opens) = (Stage::Ready, is_like);
            }
            return out;
        }
        self.creating = Some(Creating {
            once,
            making: self.making.clone(),
            stage: Stage::Waits,
            given: None,
            opens: true,
        });
        self.write_down()
    }

    /// Gives the store what isn't there yet, without waiting for a pause.
    fn write_down(&mut self) -> Outcome {
        let words = self.words();
        let errands: Vec<_> = self.keeper.write_down(words).into_iter().collect();
        if let Some(creating) = &mut self.creating
            && creating.stage == Stage::Waits
            && creating.given.is_none()
        {
            creating.given = self.keeper.given();
        }
        Outcome {
            errands,
            ..Outcome::default()
        }
    }

    /// Sends what had no clear answer again, by itself.
    fn go_again(&mut self) {
        if let Some(creating) = &mut self.creating
            && creating.stage == Stage::Unclear
        {
            (creating.stage, creating.opens) = (Stage::Ready, false);
        }
    }

    pub fn remember(&mut self, now: Now) {
        let words = self.words();
        self.keeper.remember(&words, now);
    }

    fn carried(&mut self, account: u64, step: Step, now: Now) -> Outcome {
        self.wake = step.wake.map(|after| now.ticks + after);
        let mut out = Outcome {
            dos: step.dos,
            ..Outcome::default()
        };
        for say in step.says {
            match say {
                Say::Tell(text) => out.tells.push(text),
                Say::Open(channel) => {
                    self.choosing = Choosing::default();
                    out.closes.push((account, is_choosing));
                    let room = Room {
                        account,
                        channel,
                        thread: None,
                    };
                    out.opens.push((account, crate::Pane::Room(room)));
                }
                Say::Saved(_) => out.tells.push("Your note is saved.".to_owned()),
                Say::Lost(words) => {
                    let words = words.into_iter().map(|words| (account, words));
                    out.rescued.extend(words);
                }
            }
        }
        self.remember(now);
        out
    }

    /// What is in this field.
    fn text(&self, text: &Text, field: usize) -> String {
        match text {
            Text::Note(about) => self.people.note(about).text,
            Text::Reason(user) => self.reasons.get(user).cloned().unwrap_or_default(),
            Text::NewChannel if field == 0 => self.making.name.clone(),
            Text::NewChannel => self.making.topic.clone(),
            Text::NewCategory => self.making.category_name.clone(),
        }
    }

    fn write(&mut self, text: &Text, field: usize, words: String) {
        match text {
            Text::Note(about) => self.people.write_note(about, words),
            Text::Reason(user) if words.trim().is_empty() => {
                self.reasons.remove(user);
            }
            Text::Reason(user) => {
                self.reasons.insert(user.clone(), words);
            }
            Text::NewChannel if field == 0 => self.making.name = words,
            Text::NewChannel => self.making.topic = words,
            Text::NewCategory => self.making.category_name = words,
        }
    }

    fn field(&self, text: &Text, at: usize) -> paper::Field {
        let words = self.text(text, at);
        let held = self.held.get(&(text.clone(), at));
        let fill = match held {
            Some(held) => held.fill(&words),
            None => Held::default().fill(&words),
        };
        let count = words.chars().count();
        let over = count.saturating_sub(text.most(at));
        let state = (over > 0).then(|| (format!("This is {over} characters too long."), true));
        paper::Field {
            label: text.label(at),
            fill,
            is_long: text.is_long(at),
            state,
            ..paper::Field::default()
        }
    }

    fn page(&self, account: u64, text: &Text) -> paper::Page {
        let mut fields: Vec<paper::Field> =
            (0..text.fields()).map(|at| self.field(text, at)).collect();
        let is_short = fields.iter().all(|field| field.state.is_none());
        let mut buttons = vec![];
        match text {
            Text::Note(about) => {
                let button = |act: fn(Id) -> Act| action(account, act(about.clone()));
                let note = self.people.note(about);
                if let Some(theirs) = note.meanwhile {
                    buttons.push(Button::other(button(Act::KeepNote), "Use mine"));
                    buttons.push(Button::other(button(Act::UndoNote), "Use the other one"));
                    if let Some(field) = fields.first_mut() {
                        field.state = Some((OTHERS.to_owned(), true));
                        field.theirs = Some(theirs);
                    }
                } else if note.changed {
                    if is_short && !note.saving && !note.loading {
                        buttons.push(Button::main(button(Act::SaveNote), "Save"));
                    }
                    buttons.push(Button::other(button(Act::UndoNote), "Discard changes"));
                    if let Some(field) = fields.first_mut().filter(|_| is_short) {
                        let words = if note.saving {
                            "Saving…"
                        } else {
                            "Not saved yet."
                        };
                        field.state = Some((words.to_owned(), false));
                    }
                }
            }
            Text::NewChannel if is_short && !self.making.name.trim().is_empty() => {
                let create = crate::channels::Act::Create;
                let create = crate::channels::action(account, create);
                buttons.push(Button::main(create, "Create channel"));
            }
            Text::NewCategory if is_short && !self.making.category_name.trim().is_empty() => {
                let create = crate::channels::Act::CreateCategory;
                let create = crate::channels::action(account, create);
                buttons.push(Button::main(create, "Create category"));
            }
            Text::Reason(_) | Text::NewChannel | Text::NewCategory => {}
        }
        let waits = matches!(text, Text::Note(about) if self.people.note(about).loading);
        paper::Page {
            fields,
            buttons,
            has_marks: false,
            // Whoever has nothing there yet begins with it.
            starts_in: (!waits && self.text(text, 0).is_empty()).then_some(0),
        }
    }
}

#[derive(Default)]
pub(crate) struct Desks(BTreeMap<u64, Desk>);

impl Desks {
    pub fn of(&self, account: u64) -> Option<&Desk> {
        self.0.get(&account)
    }

    pub fn of_mut(&mut self, account: u64) -> Option<&mut Desk> {
        self.0.get_mut(&account)
    }

    /// Whether something is written on these screens and not saved, such as a note about
    /// someone. It goes with the account. Nothing until the store has said what an earlier run left.
    pub fn has_words(&self, account: u64) -> Option<bool> {
        let desk = self.of(account)?;
        let has = !desk.words().is_empty();
        (has || desk.keeper.is_open()).then_some(has)
    }

    pub fn accounts(&self) -> Vec<u64> {
        self.0.keys().copied().collect()
    }

    /// Lets the people of an account decide something.
    pub fn call(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        now: Now,
        act: impl FnOnce(&mut People, &mut Accounts, Now) -> Step,
    ) -> Outcome {
        let Some(desk) = self.0.get_mut(&account) else {
            return Outcome::default();
        };
        let step = act(&mut desk.people, accounts, now);
        desk.carried(account, step, now)
    }

    /// Opens what these screens need, and closes what only the others did.
    pub fn follow(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        wanted: Wanted,
        now: Now,
    ) -> Outcome {
        let Some(desk) = self.0.get_mut(&account) else {
            return Outcome::default();
        };
        if desk.wanted == wanted {
            return Outcome::default();
        }
        desk.held.retain(|(text, _), _| match text {
            Text::Note(about) => wanted.notes.contains(about),
            _ => true,
        });
        let old = std::mem::take(&mut desk.wanted);
        for of in old.lists.difference(&wanted.lists) {
            desk.people.close(*of);
        }
        for about in old.notes.difference(&wanted.notes) {
            desk.people.close_note(about);
        }
        let mut out = Outcome::default();
        for of in wanted.lists.difference(&old.lists) {
            out.join(self.call(accounts, account, now, |people, accounts, now| {
                people.open(accounts, *of, now)
            }));
        }
        for about in wanted.notes.difference(&old.notes) {
            out.join(self.call(accounts, account, now, |people, accounts, now| {
                people.open_note(accounts, about, now)
            }));
        }
        if old.people != wanted.people {
            let shown = wanted.people.clone();
            out.join(self.call(accounts, account, now, |people, accounts, now| {
                people.show(accounts, shown, now)
            }));
        }
        if let Some(desk) = self.0.get_mut(&account) {
            desk.wanted = wanted;
        }
        out
    }

    /// The store of an account has something to say.
    pub fn back(&mut self, accounts: &mut Accounts, account: u64, what: What, now: Now) -> Outcome {
        let Some(desk) = self.0.get_mut(&account) else {
            return Outcome::default();
        };
        let mut written = Outcome::default();
        match what {
            What::Opened(words) => {
                // What another version wrote, and this one can't read, counts as nothing.
                let kept: Kept = serde_json::from_str(&words).unwrap_or_default();
                if let Some(notes) = &kept.notes {
                    desk.people.restore(notes);
                }
                // What was typed before the store could be read stands beside what it had.
                for (user, reason) in kept.reasons {
                    let now = desk.reasons.entry(user).or_default();
                    *now = both("", now, &reason);
                }
                if desk.making == Making::default() {
                    desk.making = kept.making;
                } else if kept.creating.as_ref().map(|older| &older.making) != Some(&kept.making) {
                    // The form of a channel that is on its way has nothing that anybody lacks.
                    desk.making.take_in(&kept.making);
                }
                desk.keeper.opened(&words);
                if let Some(older) = kept.creating {
                    // What had no answer goes first. But if the store took so long that the new
                    // one has left without it, an answer would count for the wrong one.
                    let new = desk.creating.as_ref();
                    if new.is_none_or(|new| new.stage == Stage::Waits) {
                        desk.creating = Some(older);
                        desk.go_again();
                    } else {
                        written.tells.push(TOO_OLD.to_owned());
                    }
                } else if desk.creating.is_some() {
                    written = desk.write_down();
                }
            }
            other => {
                // If the store can't take it, sending it is still better than nothing.
                if let Some(creating) = &mut desk.creating
                    && creating.stage == Stage::Waits
                    && match &other {
                        // An answer about what it was given before says nothing of this.
                        What::Kept(words) | What::Unkept(words) => creating.given == Some(*words),
                        What::Unopened => true,
                        What::Opened(_) | What::Rested => false,
                    }
                {
                    creating.stage = Stage::Ready;
                }
                return Outcome {
                    tells: desk.keeper.hear(other, now).into_iter().collect(),
                    ..Outcome::default()
                };
            }
        }
        written.join(self.call(accounts, account, now, People::tick));
        written
    }
}

/// Whoever has left the workspace needs no reason any more.
fn left(told: &Told) -> Option<Id> {
    let Told::News { news, .. } = told else {
        return None;
    };
    let News::Event {
        stream,
        kind,
        data: Some(data),
        ..
    } = news
    else {
        return None;
    };
    if stream != "workspace" || kind != "member" {
        return None;
    }
    let change = MemberChange::deserialize(data).ok()?;
    change.member.is_none().then_some(change.user)
}

impl Part for Desks {
    fn told(&mut self, accounts: &mut Accounts, told: &Told, now: Now) -> Outcome {
        match told {
            Told::Ready { .. } | Told::SignedIn { .. } => {
                let mut out = Outcome::default();
                let there: Vec<u64> = accounts.signed_in().map(|one| one.number).collect();
                self.0.retain(|number, _| there.contains(number));
                for account in accounts.signed_in() {
                    self.0.entry(account.number).or_insert_with(|| {
                        let desk = Desk::new(account);
                        out.errands.push(desk.keeper.open());
                        desk
                    });
                }
                out
            }
            Told::Left { number, .. } => {
                self.0.remove(number);
                Outcome::default()
            }
            Told::News { number, .. } | Told::Answer { number, .. } => {
                if let Some((desk, user)) = self.0.get_mut(number).zip(left(told)) {
                    desk.reasons.remove(&user);
                    desk.choosing.keep(|other| *other != user);
                }
                if let Told::News {
                    news: News::Welcome { .. },
                    ..
                } = told
                    && let Some(desk) = self.0.get_mut(number)
                {
                    desk.go_again();
                }
                // The call writes down what is left. A note goes to its author first.
                if is_outside(accounts, *number)
                    && let Some(desk) = self.0.get_mut(number)
                {
                    desk.reasons.clear();
                    desk.making = Making::default();
                    desk.creating = None;
                    desk.choosing = Choosing::default();
                }
                self.call(accounts, *number, now, |people, accounts, now| {
                    people.told(accounts, told, now)
                })
            }
            _ => Outcome::default(),
        }
    }

    fn wake(&self) -> Option<u64> {
        let desks = self.0.values();
        let wakes = desks.flat_map(|desk| [desk.wake, desk.keeper.wake()]);
        wakes.flatten().min()
    }

    fn tick(&mut self, accounts: &mut Accounts, now: Now) -> Outcome {
        let mut out = Outcome::default();
        for account in self.accounts() {
            let Some(desk) = self.0.get_mut(&account) else {
                continue;
            };
            if desk.keeper.is_due(now) {
                let words = desk.words();
                out.errands.extend(desk.keeper.write_down(words));
            }
            if desk.wake.is_some_and(|at| at <= now.ticks) {
                out.join(self.call(accounts, account, now, People::tick));
            }
        }
        out
    }

    fn is_busy(&self) -> bool {
        self.0.values().any(|desk| desk.people.is_busy())
    }

    fn pause(&mut self, _: &mut Accounts, _: Now) -> Outcome {
        let mut out = Outcome::default();
        for desk in self.0.values_mut() {
            let words = desk.words();
            out.errands.extend(desk.keeper.rest(words));
        }
        out
    }

    fn is_resting(&self) -> bool {
        self.0.values().any(|desk| desk.keeper.is_resting())
    }

    fn go_on(&mut self, _: &mut Accounts, _: Now) -> Outcome {
        for desk in self.0.values_mut() {
            desk.keeper.go_on();
        }
        Outcome::default()
    }

    fn page(&self, _: &Accounts, (account, paper): (u64, &Paper), _: Now) -> Option<paper::Page> {
        let Paper::People(text) = paper else {
            return None;
        };
        Some(self.of(account)?.page(account, text))
    }

    fn held(&mut self, (account, paper, field): At<'_>) -> Option<&mut Held> {
        let Paper::People(text) = paper else {
            return None;
        };
        let desk = self.0.get_mut(&account).filter(|_| field < text.fields())?;
        Some(desk.held.entry((text.clone(), field)).or_default())
    }

    fn wrote(
        &mut self,
        _: &mut Accounts,
        (account, paper, field): At<'_>,
        typing: Typing,
        now: Now,
    ) -> Outcome {
        if let (Paper::People(text), Some(desk)) = (paper, self.0.get_mut(&account))
            && field < text.fields()
        {
            let known = desk.text(text, field);
            let held = desk.held.entry((text.clone(), field)).or_default();
            let both = held.wrote(typing.text, typing.chosen, typing.is_composing, &known);
            if both != known {
                desk.write(text, field, both);
                desk.remember(now);
            }
        }
        Outcome::default()
    }
}
