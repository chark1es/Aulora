//! What someone can set: one `aulora-settings` for every account that is signed in, for all
//! screens that show or change something of it. It opens and closes the pages with the
//! screens, asks for the password when the server wants it, and keeps what isn't saved.
//!
//! A screen names its pages in `Pane::settings_pages`. For fields it has a
//! [`Paper::Setting`], and `label`, `is_long`, `most` and `Desk::may_write` say how they are.

use std::collections::{BTreeMap, BTreeSet};

use aulora_account::{Account, Accounts, Do, Now, Told};
use aulora_api::{
    Code, Command, Id,
    access::Permission,
    identity::DeleteAccount,
    people::{GetStatus, MAX_BIO, MAX_STATUS_TEXT},
};
use aulora_api_client::{News, Secret, sign_in::PendingVisit};
use aulora_conversation::has_unsent_words;
use aulora_settings::{Field, Page, Say, Settings, Step};
use aulora_storage::Store;
use serde::{Deserialize, Serialize};

use crate::{
    Client, Errand, Pane, account, channels,
    chat::Room,
    input::Held,
    paper::{self, At, Paper, Typing},
    sections::{Fits, Outcome, Part},
    stores::Work,
    view::{Action, Button, Typed},
};

/// How long after a change it is written down. Nobody waits for it.
const SOON: u64 = 400;
const SLOT: &str = "settings";
const OTHERS: &str = "Somebody else has changed this since you began. Choose which one to keep.";
const SAVED: &str = "Saved.";

/// What the store has of one account's settings, sealed like the rest of it. No password and
/// no code is ever in it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// Words that aren't saved, by their page.
    pages: Vec<(Page, String)>,
    /// Someone is at a provider in the browser, and the phone may end the app meanwhile.
    visit: Option<PendingVisit>,
}

#[derive(Debug, PartialEq)]
enum Todo {
    Open,
    Keep(Kept),
    /// Whether something in these channels is written and not sent. The number comes back.
    Unsent(u64, Vec<Id>),
    /// Comes back after everything that was given before it.
    Rest,
}

/// Work for an account's store, in its thread.
#[derive(Debug, PartialEq)]
pub struct Job {
    me: Id,
    todo: Todo,
}

/// What came of it.
#[derive(Debug, PartialEq)]
pub enum Back {
    Opened(Kept),
    Unsent(u64, bool),
    Rested,
}

impl Job {
    pub(crate) fn run(self, store: &mut Store) -> Option<Back> {
        let stream = format!("user:{}", self.me);
        match self.todo {
            Todo::Open => {
                let draft = store.draft(&stream, SLOT).unwrap_or_default();
                // What another version wrote, and this one can't read, is left alone.
                Some(Back::Opened(
                    serde_json::from_str(&draft.text).unwrap_or_default(),
                ))
            }
            Todo::Keep(kept) => {
                let draft = store.draft(&stream, SLOT).ok()?;
                let text = if kept == Kept::default() {
                    String::new()
                } else {
                    serde_json::to_string(&kept).ok()?
                };
                // Only this thread writes there, so nobody was faster. If the disk is full,
                // the words last until the app ends.
                let _ = store.save_draft(&stream, SLOT, draft.revision, &text);
                None
            }
            Todo::Unsent(number, channels) => {
                let has = has_unsent_words(store, &stream, &channels);
                Some(Back::Unsent(number, has))
            }
            Todo::Rest => Some(Back::Rested),
        }
    }
}

/// The settings of one account, and what belongs to the screens that show them.
pub(crate) struct Desk {
    pub settings: Settings,
    me: Id,
    wake: Option<u64>,
    /// Those that are open for a screen now.
    pages: BTreeSet<Page>,
    /// What the fields on the screens have.
    held: BTreeMap<(Page, Field), Held>,
    /// What the store has.
    kept: Kept,
    /// The store has said what was there. Before that nothing may replace it.
    is_open: bool,
    keep_at: Option<u64>,
    is_resting: bool,
    /// The screen for the password or code was opened.
    proves: bool,
    /// The account goes, once the server has said so.
    deletes: bool,
    /// The session ended while that was on its way, so nobody will ever say how it went.
    was_cut_off: bool,
    /// What the store was last asked about unsent words, while the account's screen is open.
    asked: Option<Vec<Id>>,
    asks: u64,
    unsent: Option<bool>,
    /// Closes with the next change that works, because it was only there for that.
    pub closes: Option<Fits>,
    /// The session or the device that someone ends now.
    pub ending: Option<Id>,
    /// The server has made the channel or the category that someone wanted.
    pub made: bool,
}

impl Desk {
    fn new(account: &Account) -> Self {
        Self {
            settings: Settings::new(account.number),
            me: account.kept.user.clone(),
            wake: None,
            pages: BTreeSet::new(),
            held: BTreeMap::new(),
            kept: Kept::default(),
            is_open: false,
            keep_at: None,
            is_resting: false,
            proves: false,
            deletes: false,
            was_cut_off: false,
            asked: None,
            asks: 0,
            unsent: None,
            closes: None,
            ending: None,
            made: false,
        }
    }

    /// The server has the wish to delete the account, or gets it as soon as it can. While it
    /// still asks for the password, nothing has happened.
    fn is_deleting(&self) -> bool {
        self.deletes && self.settings.proof().is_none()
    }

    /// Everything that waits fails before the account leaves, also the deletion.
    fn hear(&mut self, news: &News) {
        match news {
            News::Failed { error, .. } if error.code == Code::SignInRequired => {
                self.was_cut_off |= self.is_deleting();
            }
            // The session is still good.
            News::Welcome { .. } => self.was_cut_off = false,
            _ => {}
        }
    }

    /// Asks the store whether something in these channels is written and not sent: each time that
    /// the account's screen opens, and when there are other channels. Nothing if it isn't open.
    fn look_for_words(&mut self, account: u64, channels: Option<Vec<Id>>) -> Option<Errand> {
        if self.asked == channels {
            return None;
        }
        self.unsent = None;
        self.asked.clone_from(&channels);
        self.asks += 1;
        Some(self.job(account, Todo::Unsent(self.asks, channels?)))
    }

    fn job(&self, account: u64, todo: Todo) -> Errand {
        let me = self.me.clone();
        Errand::Run {
            account,
            work: Work::Settings(Box::new(Job { me, todo })),
        }
    }

    fn current(&self) -> Kept {
        let pages = self.settings.changed_pages().into_iter();
        let pages = pages.filter_map(|page| {
            let words = self.settings.keep(&page)?;
            Some((page, words))
        });
        Kept {
            pages: pages.collect(),
            visit: self.settings.visit().cloned(),
        }
    }

    /// Writes down what isn't saved, if the store doesn't have it yet.
    fn write_down(&mut self, account: u64) -> Option<Errand> {
        self.keep_at = None;
        let now = self.current();
        if !self.is_open || now == self.kept {
            return None;
        }
        self.kept = now.clone();
        Some(self.job(account, Todo::Keep(now)))
    }

    /// Something can be another now.
    fn remember(&mut self, account: u64, now: Now) -> Option<Errand> {
        let newer = self.current();
        if newer == self.kept {
            self.keep_at = None;
            return None;
        }
        // The browser can come any moment, and with it the end of the app.
        if newer.visit != self.kept.visit {
            return self.write_down(account);
        }
        self.keep_at.get_or_insert(now.ticks + SOON);
        None
    }

    /// Passes on what a call wants. True if the server has just deleted the account.
    fn carried(&mut self, account: u64, step: Step, now: Now) -> (Outcome, bool) {
        self.wake = step.wake.map(|after| now.ticks + after);
        let mut out = Outcome {
            dos: step.dos,
            ..Outcome::default()
        };
        let security = &Page::Security;
        let mut secured = false;
        for say in step.says {
            match say {
                Say::Tell { page, text } => {
                    // Its screen shows it for as long as it holds.
                    if self.settings.problem(&page) != Some(text.as_str()) {
                        out.tells.push(text);
                    }
                }
                Say::Done { page } => {
                    // On this page a category is the only thing that can be done.
                    self.made |= page == Page::Channels;
                    secured |= page == *security;
                    if matches!(page, Page::Profile | Page::Person(_)) {
                        out.tells.push(SAVED.to_owned());
                    }
                }
                Say::Made { page } => {
                    if matches!(page, Page::Channel(_)) {
                        self.made = true;
                        // It was only there to make this one.
                        out.closes.push((account, channels::is_making));
                    }
                    out.opens
                        .extend(made(account, page).map(|pane| (account, pane)));
                }
                Say::Lost { words, .. } => {
                    let words = words.into_iter().map(|one| (account, one.text));
                    out.rescued.extend(words);
                }
                // The screens show both by themselves.
                Say::Prove | Say::Reveal(_) => {}
            }
        }
        if secured {
            out.closes
                .extend(self.closes.take().map(|goes| (account, goes)));
        }
        let mut deleted = false;
        if self.deletes && !self.settings.is_doing(security, DeleteAccount::NAME) {
            self.deletes = false;
            deleted = secured;
        }
        if !self.settings.is_busy(security) {
            self.closes = None;
        }
        if !self.settings.is_busy(&Page::Devices) {
            self.ending = None;
        }
        out.errands.extend(self.remember(account, now));
        (out, deleted)
    }
}

#[derive(Default)]
pub(crate) struct Desks {
    desks: BTreeMap<u64, Desk>,
    /// The system opened the app with this address, before the stores had said who waits
    /// for it.
    returned: Option<Secret>,
    /// What to say once an account that was deleted is gone from here.
    farewells: BTreeMap<u64, String>,
}

impl Desks {
    pub fn of(&self, account: u64) -> Option<&Settings> {
        self.desks.get(&account).map(|desk| &desk.settings)
    }

    /// The session or the device that someone ends now.
    pub fn ending(&self, account: u64) -> Option<&Id> {
        self.desks.get(&account)?.ending.as_ref()
    }

    /// Whether the store has something that is written and not sent, in the channels that are
    /// known. Nothing until it has answered.
    pub fn has_unsent_words(&self, account: u64) -> Option<bool> {
        self.desks.get(&account)?.unsent
    }

    pub fn desk_mut(&mut self, account: u64) -> Option<&mut Desk> {
        self.desks.get_mut(&account)
    }

    /// Lets the settings of an account decide something.
    pub fn call(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        now: Now,
        act: impl FnOnce(&mut Settings, &mut Accounts, Now) -> Step,
    ) -> Outcome {
        let Some(desk) = self.desks.get_mut(&account) else {
            return Outcome::default();
        };
        let step = act(&mut desk.settings, accounts, now);
        let (mut out, deleted) = desk.carried(account, step, now);
        if deleted {
            let name = accounts.account(account).map(Account::name);
            let name = name.unwrap_or_default();
            // Whether the store is clear is said apart, if it isn't.
            let words = format!("Your account in {name} is deleted.");
            self.farewells.insert(account, words);
            // The session is over at the server. This takes everything off the phone too.
            out.dos.extend(accounts.sign_out(account, now));
        }
        out
    }

    /// Someone is sure that the account should go.
    pub fn delete_account(&mut self, accounts: &mut Accounts, account: u64, now: Now) -> Outcome {
        if let Some(desk) = self.desks.get_mut(&account) {
            desk.deletes = true;
        }
        self.call(accounts, account, now, |settings, accounts, now| {
            settings.change(accounts, &Page::Security, DeleteAccount {}, now)
        })
    }

    /// The server ends every session of an account that it deletes, and that can arrive before
    /// the answer. Then nothing of the account may stay here either.
    pub fn ended(&mut self, told: Told) -> Told {
        let Told::Left {
            number,
            name,
            by_server: true,
        } = told
        else {
            return told;
        };
        let desk = self.desks.get(&number);
        let goes = desk.is_some_and(|desk| desk.was_cut_off || desk.is_deleting());
        if goes {
            let words = format!(
                "You were signed out of {name} while your account there was being deleted. If you \
                 can still sign in, it wasn’t deleted."
            );
            self.farewells.insert(number, words);
        }
        Told::Left {
            number,
            name,
            by_server: !goes,
        }
    }

    /// What there is to say about an account that has just left.
    pub fn farewell(&mut self, account: u64) -> Option<String> {
        self.farewells.remove(&account)
    }

    /// No browser opened, or someone closed the page of the provider.
    pub fn no_browser(&mut self) {
        for desk in self.desks.values_mut() {
            desk.settings.forget_visit(true);
        }
    }

    /// The store of an account has something to say.
    pub fn back(&mut self, accounts: &mut Accounts, account: u64, back: Back, now: Now) -> Outcome {
        let Some(desk) = self.desks.get_mut(&account) else {
            return Outcome::default();
        };
        match back {
            Back::Rested => {
                desk.is_resting = false;
                return Outcome::default();
            }
            Back::Unsent(number, has) => {
                if number == desk.asks && desk.asked.is_some() {
                    desk.unsent = Some(has);
                }
                return Outcome::default();
            }
            Back::Opened(kept) => {
                for (page, words) in &kept.pages {
                    desk.settings.restore(page, words);
                }
                let visit = kept.visit.clone().filter(|visit| !visit.is_over(now.unix));
                if let Some(visit) = visit.filter(|_| desk.settings.visit().is_none()) {
                    desk.settings.resume(visit);
                }
                desk.kept = kept;
                desk.is_open = true;
            }
        }
        let waits = self.desks.values().any(|desk| !desk.is_open);
        let address = self.returned.clone();
        if !waits {
            self.returned = None;
        }
        self.call(accounts, account, now, |settings, accounts, now| {
            let Some(address) = address else {
                return settings.tick(accounts, now);
            };
            settings.told(accounts, &Told::Returned { address }, now)
        })
    }

    /// Opens the pages of these screens, and closes those of the others.
    fn follow(
        &mut self,
        accounts: &mut Accounts,
        account: u64,
        wanted: BTreeSet<Page>,
        now: Now,
    ) -> Outcome {
        let mut out = Outcome::default();
        let Some(desk) = self.desks.get_mut(&account) else {
            return out;
        };
        if desk.pages == wanted {
            return out;
        }
        desk.held.retain(|(page, _), _| wanted.contains(page));
        let old = std::mem::replace(&mut desk.pages, wanted.clone());
        // The new ones first, so that an answer that both need stays.
        for page in wanted.difference(&old) {
            out.join(
                self.call(accounts, account, now, |settings, accounts, now| {
                    settings.open(accounts, page, now)
                }),
            );
        }
        for page in old.difference(&wanted) {
            out.join(
                self.call(accounts, account, now, |settings, accounts, now| {
                    settings.close(accounts, page, now)
                }),
            );
        }
        out
    }

    fn each(&mut self, mut call: impl FnMut(&mut Self, u64) -> Outcome) -> Outcome {
        let mut out = Outcome::default();
        for account in self.accounts() {
            out.join(call(self, account));
        }
        out
    }

    fn accounts(&self) -> Vec<u64> {
        self.desks.keys().copied().collect()
    }
}

impl Part for Desks {
    fn told(&mut self, accounts: &mut Accounts, told: &Told, now: Now) -> Outcome {
        match told {
            Told::Ready { .. } | Told::SignedIn { .. } => {
                let mut out = Outcome::default();
                let there: Vec<u64> = accounts.all().iter().map(|one| one.number).collect();
                self.desks.retain(|number, _| there.contains(number));
                for account in accounts.all() {
                    let number = account.number;
                    if self.desks.contains_key(&number) {
                        continue;
                    }
                    let desk = Desk::new(account);
                    out.errands.push(desk.job(number, Todo::Open));
                    self.desks.insert(number, desk);
                }
                out
            }
            Told::Left { number, .. } => {
                self.desks.remove(number);
                Outcome::default()
            }
            Told::News { number, .. } | Told::Answer { number, .. } => {
                if let (Told::News { news, .. }, Some(desk)) = (told, self.desks.get_mut(number)) {
                    desk.hear(news);
                }
                self.call(accounts, *number, now, |settings, accounts, now| {
                    settings.told(accounts, told, now)
                })
            }
            Told::Returned { address } => {
                if self.desks.values().any(|desk| !desk.is_open) {
                    self.returned = Some(address.clone());
                }
                self.each(|this, account| {
                    this.call(accounts, account, now, |settings, accounts, now| {
                        settings.told(accounts, told, now)
                    })
                })
            }
            Told::Fetched { .. } | Told::Version { .. } | Told::Unsaved | Told::Untold => {
                Outcome::default()
            }
        }
    }

    fn wake(&self) -> Option<u64> {
        let desks = self.desks.values();
        let wakes = desks.flat_map(|desk| [desk.wake, desk.keep_at]);
        wakes.flatten().min()
    }

    fn tick(&mut self, accounts: &mut Accounts, now: Now) -> Outcome {
        self.each(|this, account| {
            let mut out = Outcome::default();
            let Some(desk) = this.desks.get_mut(&account) else {
                return out;
            };
            if desk.keep_at.is_some_and(|at| at <= now.ticks) {
                out.errands.extend(desk.write_down(account));
            }
            if desk.wake.is_some_and(|at| at <= now.ticks) {
                out.join(this.call(accounts, account, now, Settings::tick));
            }
            out
        })
    }

    fn is_busy(&self) -> bool {
        let mut desks = self.desks.values();
        desks.any(|desk| desk.pages.iter().any(|page| desk.settings.is_busy(page)))
    }

    fn pause(&mut self, _: &mut Accounts, _: Now) -> Outcome {
        let mut out = Outcome::default();
        for (account, desk) in &mut self.desks {
            if let Some(errand) = desk.write_down(*account) {
                out.errands.push(errand);
                out.errands.push(desk.job(*account, Todo::Rest));
                desk.is_resting = true;
            }
        }
        out
    }

    fn is_resting(&self) -> bool {
        self.desks.values().any(|desk| desk.is_resting)
    }

    fn go_on(&mut self, _: &mut Accounts, _: Now) -> Outcome {
        for desk in self.desks.values_mut() {
            desk.is_resting = false;
        }
        Outcome::default()
    }

    fn page(
        &self,
        accounts: &Accounts,
        (account, paper): (u64, &Paper),
        now: Now,
    ) -> Option<paper::Page> {
        let (page, fields) = written(paper)?;
        let desk = self.desks.get(&account)?;
        let own = accounts.account(account)?;
        Some(desk.page(own, page, fields, now))
    }

    fn held(&mut self, (account, paper, field): At<'_>) -> Option<&mut Held> {
        let (page, fields) = written(paper)?;
        let key = (page.clone(), fields.get(field)?.clone());
        Some(self.desks.get_mut(&account)?.held.entry(key).or_default())
    }

    fn wrote(
        &mut self,
        accounts: &mut Accounts,
        (account, paper, field): At<'_>,
        typing: Typing,
        now: Now,
    ) -> Outcome {
        let mut out = Outcome::default();
        let Some((page, fields)) = written(paper) else {
            return out;
        };
        let own = accounts.account(account).zip(self.desks.get_mut(&account));
        let Some(((own, desk), field)) = own.zip(fields.get(field)) else {
            return out;
        };
        let known = desk.settings.field(own, page, field).text;
        let held = desk.held.entry((page.clone(), field.clone())).or_default();
        let both = held.wrote(typing.text, typing.chosen, typing.is_composing, &known);
        if both != known {
            desk.settings.write(own, page, field.clone(), both);
            out.errands.extend(desk.remember(account, now));
        }
        out
    }
}

/// The page and the fields of a paper. Every other one belongs to another section.
fn written(paper: &Paper) -> Option<(&Page, &[Field])> {
    match paper {
        Paper::Setting(page, fields) => Some((page, fields)),
        Paper::Board(_) | Paper::Note(_) | Paper::NoteName(_) | Paper::People(_) => None,
    }
}

/// What opens once something new exists.
fn made(account: u64, page: Page) -> Option<Pane> {
    let Page::Channel(channel) = page else {
        return None;
    };
    Some(Pane::Room(Room {
        account,
        channel,
        thread: None,
    }))
}

pub(crate) fn label(page: &Page, field: &Field) -> &'static str {
    match (page, field) {
        (Page::Profile, Field::Name) => "Your name",
        (Page::Profile, Field::About) => "About you",
        (Page::Person(_), Field::Name) => "Nickname",
        (Page::Profile, Field::Status) => "What are you up to?",
        (Page::Channel(_), Field::About) => "Topic",
        (Page::Role(_), Field::Color) => "Color, such as #0e9f8e",
        (_, Field::About) => "Description",
        _ => "Name",
    }
}

/// Whether it has several lines.
pub(crate) fn is_long(field: &Field) -> bool {
    matches!(field, Field::About)
}

/// The most characters that the server takes.
pub(crate) fn most(page: &Page, field: &Field) -> Option<usize> {
    match (page, field) {
        (Page::Profile, Field::About) => Some(MAX_BIO),
        (Page::Profile, Field::Status) => Some(MAX_STATUS_TEXT),
        (Page::Channel(_), Field::About) => Some(channels::MAX_TOPIC),
        (Page::Channel(_) | Page::Category(_), Field::Name) => Some(channels::MAX_NAME),
        _ => None,
    }
}

impl Desk {
    /// Whether this person can change the fields of this page now. The server decides.
    pub(crate) fn may_write(&self, account: &Account, page: &Page, now: Now) -> bool {
        let own = &account.kept.user;
        match page {
            Page::Profile => true,
            Page::Person(user) if user == own => {
                let rights = self.settings.rights(account, now);
                rights.is_ok_and(|rights| rights.may(Permission::ChangeOwnNickname).is_ok())
            }
            _ => self.settings.sees(account, page, now).is_ok(),
        }
    }

    fn page(&self, account: &Account, page: &Page, fields: &[Field], now: Now) -> paper::Page {
        let settings = &self.settings;
        let (mut changed, mut contested, mut over) = (false, false, false);
        let mut may =
            self.may_write(account, page, now) && account::is_known(settings, account, page);
        if fields.contains(&Field::Status) {
            may &= settings.answer(&GetStatus {}).value.is_some();
        }
        let shown = fields.iter().map(|field| {
            let written = settings.field(account, page, field);
            changed |= written.changed;
            contested |= written.meanwhile.is_some();
            let count = written.text.chars().count();
            let too_long = most(page, field).map_or(0, |most| count.saturating_sub(most));
            over |= too_long > 0;
            let state = if too_long > 0 {
                Some((format!("This is {too_long} characters too long."), true))
            } else if written.meanwhile.is_some() {
                Some((OTHERS.to_owned(), true))
            } else if settings.is_saving(page, field) {
                Some(("Saving…".to_owned(), false))
            } else {
                let unsaved = || ("Not saved yet.".to_owned(), false);
                written.changed.then(unsaved)
            };
            let held = self.held.get(&(page.clone(), field.clone()));
            paper::Field {
                label: label(page, field),
                fill: match held {
                    Some(held) => held.fill(&written.text),
                    None => Held::default().fill(&written.text),
                },
                is_long: is_long(field),
                is_locked: !may,
                state,
                theirs: written.meanwhile,
                ..paper::Field::default()
            }
        });
        let shown: Vec<paper::Field> = shown.collect();
        let button = |act: fn(Page, Vec<Field>) -> Act| {
            Action::Setting(account.number, act(page.clone(), fields.to_vec()))
        };
        let mut buttons = vec![];
        if contested {
            buttons.push(Button::main(button(Act::Mine), "Use mine"));
            buttons.push(Button::other(button(Act::Theirs), "Use theirs"));
        } else if changed {
            if may && !over && !settings.is_busy(page) {
                buttons.push(Button::main(button(Act::Save), "Save"));
            }
            buttons.push(Button::other(button(Act::Discard), "Discard changes"));
        }
        // Whoever has nothing there yet begins with it. Otherwise they may only want to look.
        let first = fields.first();
        let is_empty =
            first.is_some_and(|field| settings.field(account, page, field).text.is_empty());
        paper::Page {
            fields: shown,
            buttons,
            has_marks: false,
            starts_in: (may && is_empty).then_some(0),
        }
    }
}

/// What a button below the fields of a page means, for these fields only. Another screen can
/// have other ones of the same page, with something half done in them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    Save(Page, Vec<Field>),
    /// Goes on over what somebody else wrote in the same place.
    Mine(Page, Vec<Field>),
    Theirs(Page, Vec<Field>),
    Discard(Page, Vec<Field>),
}

impl Client {
    /// Lets the settings of an account decide something, and passes on what they want.
    pub(crate) fn with_settings(
        &mut self,
        account: u64,
        now: Now,
        act: impl FnOnce(&mut Settings, &mut Accounts, Now) -> Step,
    ) -> Vec<Do> {
        let desks = &mut self.sections.setting;
        let outcome = desks.call(&mut self.accounts, account, now, act);
        self.take(outcome)
    }

    /// Someone closed the page of a provider that the app had opened over itself, as an iPhone
    /// does. If they were signing in, that goes one step back.
    pub fn visit_closed(&mut self, now: Now) -> Vec<Do> {
        if self.accounts.enter().is_some() {
            return self.act(&Action::Back, &Typed::default(), now);
        }
        let mut out = vec![];
        for account in self.sections.setting.accounts() {
            out.extend(self.with_settings(account, now, |settings, accounts, now| {
                settings.forget_visit(false);
                settings.tick(accounts, now)
            }));
        }
        self.settled(&mut out, now);
        out
    }

    pub(crate) fn setting_act(&mut self, account: u64, act: &Act, now: Now) -> Vec<Do> {
        self.notice = None;
        let number = account;
        let (Act::Save(page, shown)
        | Act::Mine(page, shown)
        | Act::Theirs(page, shown)
        | Act::Discard(page, shown)) = act;
        let own = self.accounts.account(number);
        let Some((own, desk)) = own.zip(self.sections.setting.desk_mut(number)) else {
            return vec![];
        };
        let contested = |field: &Field| desk.settings.field(own, page, field).meanwhile.is_some();
        let mut fields = desk.settings.changed(page);
        fields.retain(|field| shown.contains(field) && contested(field));
        match act {
            Act::Save(..) => {
                return self.with_settings(number, now, |settings, accounts, now| {
                    settings.save_some(accounts, page, shown, now)
                });
            }
            Act::Mine(..) => {
                for field in &fields {
                    desk.settings.insist(own, page, field);
                }
            }
            Act::Theirs(..) => {
                for field in &fields {
                    desk.settings.undo(page, field);
                }
            }
            Act::Discard(..) => {
                for field in shown {
                    desk.settings.undo(page, field);
                }
            }
        }
        self.with_settings(number, now, Settings::tick)
    }

    /// Opens the pages of whatever is open now, and closes the others. Also the screen for the
    /// password or code comes and goes here.
    pub(crate) fn follow_settings(&mut self, now: Now) -> Vec<Do> {
        let mut out = vec![];
        for account in self.sections.setting.accounts() {
            let Some(own) = self.accounts.account(account) else {
                continue;
            };
            let me = &own.kept.user;
            let top = self.panes.open(&account).last();
            let may_leave = matches!(top, Some(Pane::Account | Pane::Own(account::Pane::Prove)));
            // Those that are here so far. The others are asked about once they come.
            let channels = own.lists.channels().map(|channel| channel.id.clone());
            let channels = may_leave.then(|| channels.collect());
            let desk = self.sections.setting.desk_mut(account);
            let looks = desk.and_then(|desk| desk.look_for_words(account, channels));
            self.rooms.errands.extend(looks);
            let panes = self.panes.open(&account).iter();
            let wanted = panes.flat_map(|pane| pane.settings_pages(me)).collect();
            let desks = &mut self.sections.setting;
            let outcome = desks.follow(&mut self.accounts, account, wanted, now);
            out.extend(self.take(outcome));
            out.extend(self.follow_proof(account, now));
        }
        out
    }

    fn follow_proof(&mut self, account: u64, now: Now) -> Vec<Do> {
        let prove = Pane::Own(account::Pane::Prove);
        let is_shown = self.panes.open(&account).contains(&prove);
        let Some(desk) = self.sections.setting.desk_mut(account) else {
            return vec![];
        };
        let was_asked = desk.proves;
        desk.proves = desk.settings.proof().is_some();
        match (desk.proves, was_asked, is_shown) {
            (true, false, _) => {
                self.panes.add(account, prove);
            }
            // Someone went back, so they would rather not.
            (true, true, false) => {
                desk.proves = false;
                return self.with_settings(account, now, Settings::dismiss_proof);
            }
            (false, _, true) => {
                let goes = |pane: &Pane| *pane == Pane::Own(account::Pane::Prove);
                self.panes.cut_in(&account, goes);
            }
            _ => {}
        }
        vec![]
    }
}
