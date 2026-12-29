//! Changes that go to GitHub or Google. They go through the outbox to the server, which hands
//! them on and says later what came of it. Until then nobody may think that they are done.
//!
//! The outbox has a letter until the server takes it. After that it is kept here, because GitHub
//! or Google can still refuse it, and nobody else has the words then.

use std::collections::{BTreeMap, BTreeSet};

use aulora_api::{
    Code, Command, Failure, Id,
    calendar::{
        Answer, Create, Delete, Draft, GetWrite, Reach, Respond, Update, When, Write, Written,
    },
    github::{GetSent, SendComment, Sent},
};
use aulora_client_chat::outbox::{Posted, Posting};
use aulora_client_connections::{
    calendar::Span,
    day::{Date, Offset},
    github::UNSURE,
};
use aulora_storage::Store;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Ctx, Order, Part,
    cabinet::{Came, Job},
    loaded::parse,
};

/// The numbers of those that the server has taken, or that are only here. Each has a slot of its
/// own on the device, so that many of them don't become too much for one.
pub(crate) const KEPT: &str = "connections.letters";
const ONE: &str = "connections.letter.";
const UNKEPT: &str = "This couldn’t be saved on this device. Copy what you wrote before you quit.";
/// How many places to look at if the list of them is damaged.
const PLACES: u32 = 64;
/// How long until somebody asks again what came of one. Longer each time.
const SOON_MS: i64 = 3_000;
const LATEST_MS: i64 = 10 * 60 * 1000;
const UNSURE_EVENT: &str = "Nobody knows any more whether this change arrived. Look in Google \
    Calendar before you send it again.";
const NOT_NOW: &str = "This device can’t do that right now. Try again.";

/// What someone wants to change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Wish {
    Comment {
        /// The ID of the GitHub account that it was written with.
        account: String,
        repository: String,
        number: u64,
        body: String,
    },
    Create {
        calendar: Id,
        draft: Draft,
    },
    Update {
        calendar: Id,
        event: String,
        version: String,
        /// Of the series, for one of its times that was changed on its own.
        #[serde(default)]
        series_version: Option<String>,
        draft: Draft,
        /// Let Google mail the guests.
        notify: bool,
        /// Which times of a series. These two are missing in what older versions kept.
        #[serde(default)]
        reach: Reach,
        /// [`at`](aulora_client_connections::invite::at) of the one that was changed.
        #[serde(default)]
        at: Option<When>,
    },
    Delete {
        calendar: Id,
        event: String,
        version: String,
        #[serde(default)]
        series_version: Option<String>,
        /// For the words, because the event is gone then.
        title: String,
        notify: bool,
        #[serde(default)]
        reach: Reach,
        #[serde(default)]
        at: Option<When>,
    },
    /// An answer to an invitation.
    Respond {
        calendar: Id,
        event: String,
        version: String,
        #[serde(default)]
        series_version: Option<String>,
        /// For the words.
        title: String,
        reach: Reach,
        at: Option<When>,
        answer: Answer,
        note: String,
        /// Let Google mail the organizer.
        notify: bool,
    },
}

impl Wish {
    /// Reads what the outbox has. The title of a deleted or answered event isn't in there.
    fn read(name: &str, args: &Value) -> Option<Self> {
        let args = args.clone();
        Some(match name {
            SendComment::NAME => {
                let one: SendComment = serde_json::from_value(args).ok()?;
                Self::Comment {
                    account: one.account,
                    repository: one.repository,
                    number: one.number,
                    body: one.body,
                }
            }
            Create::NAME => {
                let one: Create = serde_json::from_value(args).ok()?;
                Self::Create {
                    calendar: one.calendar,
                    draft: one.draft,
                }
            }
            Update::NAME => {
                let one: Update = serde_json::from_value(args).ok()?;
                Self::Update {
                    calendar: one.calendar,
                    event: one.event,
                    version: one.version,
                    series_version: one.series_version,
                    draft: one.draft,
                    notify: one.notify,
                    reach: one.reach,
                    at: one.at,
                }
            }
            Delete::NAME => {
                let one: Delete = serde_json::from_value(args).ok()?;
                Self::Delete {
                    calendar: one.calendar,
                    event: one.event,
                    version: one.version,
                    series_version: one.series_version,
                    title: String::new(),
                    notify: one.notify,
                    reach: one.reach,
                    at: one.at,
                }
            }
            Respond::NAME => {
                let one: Respond = serde_json::from_value(args).ok()?;
                Self::Respond {
                    calendar: one.calendar,
                    event: one.event,
                    version: one.version,
                    series_version: one.series_version,
                    title: String::new(),
                    reach: one.reach,
                    at: one.at,
                    answer: one.answer,
                    note: one.note,
                    notify: one.notify,
                }
            }
            _ => return None,
        })
    }

    fn command(&self) -> Option<(&'static str, Value)> {
        let (name, args) = match self.clone() {
            Self::Comment {
                account,
                repository,
                number,
                body,
            } => {
                let one = SendComment {
                    account,
                    repository,
                    number,
                    body,
                };
                (SendComment::NAME, serde_json::to_value(one))
            }
            Self::Create { calendar, draft } => {
                let one = Create { calendar, draft };
                (Create::NAME, serde_json::to_value(one))
            }
            Self::Update {
                calendar,
                event,
                version,
                series_version,
                draft,
                notify,
                reach,
                at,
            } => {
                let one = Update {
                    calendar,
                    event,
                    version,
                    series_version,
                    draft,
                    notify,
                    reach,
                    at,
                };
                (Update::NAME, serde_json::to_value(one))
            }
            Self::Delete {
                calendar,
                event,
                version,
                series_version,
                notify,
                reach,
                at,
                ..
            } => {
                let one = Delete {
                    calendar,
                    event,
                    version,
                    series_version,
                    notify,
                    reach,
                    at,
                };
                (Delete::NAME, serde_json::to_value(one))
            }
            Self::Respond {
                calendar,
                event,
                version,
                series_version,
                reach,
                at,
                answer,
                note,
                notify,
                ..
            } => {
                let one = Respond {
                    calendar,
                    event,
                    version,
                    series_version,
                    reach,
                    at,
                    answer,
                    note,
                    notify,
                };
                (Respond::NAME, serde_json::to_value(one))
            }
        };
        Some((name, args.ok()?))
    }

    pub fn is_comment(&self) -> bool {
        matches!(self, Self::Comment { .. })
    }

    pub(crate) fn part(&self) -> Part {
        match self {
            Self::Comment { .. } => Part::GitHub,
            _ => Part::Calendar,
        }
    }

    /// What someone wrote, for copying it. Nothing if there is nothing to copy.
    pub fn text(&self, today: Date, offset: Offset) -> Option<String> {
        let draft = match self {
            Self::Comment { body, .. } => return Some(body.clone()),
            Self::Create { draft, .. } | Self::Update { draft, .. } => draft,
            Self::Respond { note, .. } => return (!note.is_empty()).then(|| note.clone()),
            Self::Delete { .. } => return None,
        };
        let when = Span::of(&draft.start, &draft.end).map(|span| span.words(today, offset));
        let parts = [
            draft.title.clone(),
            when.unwrap_or_default(),
            draft.location.clone(),
            draft.description.clone(),
        ];
        let parts = parts.iter().map(|part| part.trim());
        let parts: Vec<_> = parts.filter(|part| !part.is_empty()).collect();
        Some(parts.join("\n"))
    }

    /// What it is, in words, such as "Changing “Standup”".
    pub fn words(&self) -> String {
        let named = |what: &str, title: &str| match title.trim() {
            "" => format!("{what} an event"),
            title => format!("{what} “{title}”"),
        };
        let of = |reach: Reach| match reach {
            Reach::One => "",
            Reach::Later => " and all later ones",
            Reach::All => " as a whole series",
        };
        match self {
            Self::Comment {
                repository, number, ..
            } => format!("Commenting on {repository}#{number}"),
            Self::Create { draft, .. } => named("Creating", &draft.title),
            Self::Update { draft, reach, .. } => named("Changing", &draft.title) + of(*reach),
            Self::Delete { title, reach, .. } => named("Deleting", title) + of(*reach),
            Self::Respond { title, .. } => named("Answering", title),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Standing {
    /// This device is still writing it down.
    New,
    /// It waits for the server.
    Waiting,
    /// The server has it, and the service doesn't yet.
    Sending,
    /// Nothing was changed, or nobody knows, as this says.
    Refused(String),
}

impl Standing {
    pub fn words(&self) -> &str {
        match self {
            Self::New | Self::Waiting => "Not sent yet",
            Self::Sending => "On its way",
            Self::Refused(why) => why,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Letter {
    /// Its ID in the outbox, for [`Services::try_again`](crate::Services::try_again) and
    /// [`Services::give_up`](crate::Services::give_up).
    pub op: Id,
    pub wish: Wish,
    pub standing: Standing,
    /// Its ID at the server, once that has it.
    sent: Option<Id>,
    /// The outbox couldn't take it, so only this has the words.
    local: bool,
    asking: Option<u64>,
    /// When to ask again, and how often somebody has.
    again_at: Option<i64>,
    tries: u32,
    /// Its number on the device.
    number: Option<u32>,
}

impl Letter {
    fn new(op: Id, wish: Wish, standing: Standing) -> Self {
        Self {
            op,
            wish,
            standing,
            sent: None,
            local: false,
            asking: None,
            again_at: None,
            tries: 0,
            number: None,
        }
    }

    /// Whether the outbox has nothing to do with it any more.
    fn is_out(&self) -> bool {
        self.sent.is_some() || self.local
    }

    /// Nobody else has the words.
    fn is_only_here(&self) -> bool {
        self.is_out() && matches!(self.standing, Standing::Refused(_))
    }

    /// Nobody knows yet what came of it.
    fn later(&mut self, now: i64) {
        let pause = (SOON_MS << self.tries.min(10)).min(LATEST_MS);
        self.tries += 1;
        self.again_at = Some(now + pause);
    }
}

/// One that the outbox doesn't have, as the device keeps it.
#[derive(Serialize, Deserialize)]
struct Kept {
    op: Id,
    wish: Wish,
    /// Nothing if it never left this device.
    sent: Option<Id>,
    /// Why, if it was refused. Otherwise it is on its way.
    refused: Option<String>,
}

/// Whether something that the device has under [`KEPT`] was refused.
pub(crate) fn has_refused(store: &Store, stream: &str) -> aulora_storage::Result<bool> {
    let text = store.draft(stream, KEPT)?.text;
    if text.is_empty() {
        return Ok(false);
    }
    // What can't be read can have some.
    let Ok(numbers) = serde_json::from_str::<BTreeSet<u32>>(&text) else {
        return Ok(true);
    };
    for number in numbers {
        let text = store.draft(stream, &slot_of(number))?.text;
        let one = serde_json::from_str::<Kept>(&text);
        if !text.is_empty() && one.is_ok_and(|one| one.refused.is_none()) {
            continue;
        }
        if !text.is_empty() {
            return Ok(true);
        }
    }
    Ok(false)
}

fn slot_of(number: u32) -> String {
    format!("{ONE}{number}")
}

/// What became of a letter that is over.
pub(crate) enum End {
    /// It is done, or may be, so whoever shows what it is about looks again.
    Look(Box<Wish>),
    /// Nothing changed for the views, or only its standing.
    Open,
}

#[derive(Default)]
pub(crate) struct Letters {
    all: Vec<Letter>,
    /// Questions about something that another run of the app sent.
    strays: Vec<(u64, bool)>,
    /// Refused ones that are sent again, by their new ID, until the outbox has that.
    again: Vec<(Id, Letter)>,
    /// Whether the device has said what it has. Nothing is written over that before.
    known: bool,
    /// Those whose text it hasn't said yet. Nothing until it has said which there are.
    missing: Option<BTreeSet<u32>>,
    /// What it has of each, by its number.
    kept: BTreeMap<u32, String>,
    /// Those that this version of the app can't read. They stay.
    foreign: BTreeSet<u32>,
    /// It was said once that something can't be saved.
    said: bool,
    /// Goes up whenever others are refused.
    changes: u64,
}

impl Letters {
    pub fn all(&self) -> &[Letter] {
        &self.all
    }

    pub fn begin(&self, ctx: &mut Ctx<'_>) {
        ctx.step.jobs.push(Job::read(KEPT));
    }

    /// Whether some are only on this device. Nothing until it has said it.
    pub fn is_any_refused(&self) -> Option<bool> {
        let any = !self.again.is_empty() || self.all.iter().any(Letter::is_only_here);
        (any || self.known).then_some(any)
    }

    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// Whether a slot in the store is one of these.
    pub fn is_own(slot: &str) -> bool {
        slot == KEPT || slot.starts_with(ONE)
    }

    /// Gives the device what is different. One is written before the list names it, and the list
    /// forgets it before it goes.
    fn keep(&mut self, ctx: &mut Ctx<'_>) {
        if !self.known {
            return;
        }
        let before: BTreeSet<u32> = self.kept.keys().copied().collect();
        let mut numbers = self.foreign.clone();
        let again = self.again.iter_mut().map(|(_, one)| one);
        for one in self.all.iter_mut().chain(again).filter(|one| one.is_out()) {
            let text = serde_json::to_string(&Kept {
                op: one.op.clone(),
                wish: one.wish.clone(),
                sent: one.sent.clone(),
                refused: match &one.standing {
                    Standing::Refused(why) => Some(why.clone()),
                    _ => None,
                },
            });
            let Ok(text) = text else { continue };
            let number = *one.number.get_or_insert_with(|| {
                let is_free = |number: &u32| {
                    !self.kept.contains_key(number) && !self.foreign.contains(number)
                };
                (0..=u32::MAX).find(is_free).unwrap_or_default()
            });
            numbers.insert(number);
            if self.kept.get(&number) != Some(&text) {
                ctx.step
                    .jobs
                    .push(Job::write(slot_of(number), text.clone()));
                self.kept.insert(number, text);
            }
        }
        let gone: Vec<u32> = before.difference(&numbers).copied().collect();
        if !gone.is_empty() || numbers.iter().any(|number| !before.contains(number)) {
            let text = if numbers.is_empty() {
                String::new()
            } else {
                serde_json::to_string(&numbers).unwrap_or_default()
            };
            ctx.step.jobs.push(Job::write(KEPT, text));
        }
        for number in gone {
            self.kept.remove(&number);
            ctx.step
                .jobs
                .push(Job::write(slot_of(number), String::new()));
        }
    }

    /// What the device had at the start, and whether it can keep what there is now.
    pub fn came(&mut self, ctx: &mut Ctx<'_>, slot: &str, came: &Came) {
        let number = slot.strip_prefix(ONE).and_then(|text| text.parse().ok());
        match came {
            Came::Found(text) if slot == KEPT => {
                if self.missing.is_some() {
                    return;
                }
                let numbers = serde_json::from_str::<BTreeSet<u32>>(text).unwrap_or_default();
                self.seek(ctx, numbers);
            }
            Came::Unread { damaged: true } if slot == KEPT && self.missing.is_none() => {
                // Only the list is lost.
                ctx.step.jobs.push(Job::give_up(KEPT));
                self.seek(ctx, (0..PLACES).collect());
            }
            Came::Unread { damaged: true } => {
                let missing = self.missing.as_mut();
                let Some(number) = number.filter(|own| missing.is_some_and(|all| all.remove(own)))
                else {
                    return;
                };
                // Nobody can read it, and it doesn't keep the others from being read.
                self.foreign.insert(number);
            }
            Came::Found(text) => {
                let missing = self.missing.as_mut();
                let Some(number) = number.filter(|own| missing.is_some_and(|all| all.remove(own)))
                else {
                    return;
                };
                self.recall(ctx, number, text);
            }
            Came::Lost => {
                // The next change tries it again.
                if let Some(text) = number.and_then(|number| self.kept.get_mut(&number)) {
                    text.clear();
                }
                if !std::mem::replace(&mut self.said, true) {
                    ctx.tell(UNKEPT);
                }
                return;
            }
            Came::Kept | Came::Unread { .. } | Came::Other(_) => return,
        }
        let is_all = self.missing.as_ref().is_some_and(BTreeSet::is_empty);
        if is_all && !self.known {
            self.known = true;
            self.changes += 1;
            self.keep(ctx);
        }
    }

    fn seek(&mut self, ctx: &mut Ctx<'_>, numbers: BTreeSet<u32>) {
        for number in &numbers {
            ctx.step.jobs.push(Job::read(slot_of(*number)));
        }
        self.missing = Some(numbers);
    }

    fn recall(&mut self, ctx: &mut Ctx<'_>, number: u32, text: &str) {
        if text.is_empty() {
            // It went, and the list was written before that.
            self.kept.insert(number, String::new());
            return;
        }
        let Ok(one) = serde_json::from_str::<Kept>(text) else {
            self.foreign.insert(number);
            return;
        };
        self.kept.insert(number, text.to_owned());
        // The outbox can still have it, if the app ended at that very moment.
        self.all.retain(|own| own.op != one.op);
        let standing = one.refused.map_or(Standing::Sending, Standing::Refused);
        let mut letter = Letter {
            local: one.sent.is_none(),
            sent: one.sent,
            number: Some(number),
            ..Letter::new(one.op, one.wish, standing)
        };
        if letter.standing == Standing::Sending {
            ask(ctx, &mut letter);
        }
        ctx.changed(letter.wish.part());
        self.all.push(letter);
    }

    /// None of them is anybody's any more, whether it was refused or is on its way.
    pub fn forget(&mut self, ctx: &mut Ctx<'_>) {
        if self.all.is_empty() && self.again.is_empty() {
            return;
        }
        for one in std::mem::take(&mut self.all) {
            ctx.changed(one.wish.part());
        }
        self.again.clear();
        self.strays.clear();
        self.changes += 1;
        self.keep(ctx);
    }

    /// `draft` is the slot and the revision that the outbox takes with it.
    pub fn post(
        &mut self,
        ctx: &mut Ctx<'_>,
        wish: Wish,
        draft: Option<(String, u64)>,
    ) -> Option<Id> {
        let op = ctx.accounts.new_id()?;
        let (name, args) = wish.command()?;
        ctx.step.orders.push(Order::Post(Posting {
            id: op.clone(),
            stream: ctx.own(),
            name: name.into(),
            args,
            draft,
        }));
        ctx.changed(wish.part());
        self.all.push(Letter::new(op.clone(), wish, Standing::New));
        Some(op)
    }

    /// Whether this device has it now. `is_back` says that a draft has the words again.
    pub fn written(
        &mut self,
        ctx: &mut Ctx<'_>,
        op: &Id,
        result: Result<(), String>,
        is_back: bool,
    ) {
        // The outbox has the words now, or the refused one comes back.
        let again = self.again.iter().position(|(new, _)| new == op);
        if let Some(at) = again {
            let (_, old) = self.again.remove(at);
            if result.is_err() {
                self.all.push(old);
            } else if !old.is_out() {
                ctx.step.orders.push(Order::GiveUp(old.op));
            }
            self.changes += 1;
            self.keep(ctx);
        }
        let Some(at) = self.all.iter().position(|one| one.op == *op) else {
            return;
        };
        ctx.changed(self.all[at].wish.part());
        match result {
            Ok(()) if self.all[at].standing == Standing::New => {
                self.all[at].standing = Standing::Waiting;
            }
            Ok(()) => {}
            Err(why) => {
                let has_words = !matches!(self.all[at].wish, Wish::Delete { .. });
                if is_back || again.is_some() || !has_words {
                    self.all.remove(at);
                } else {
                    let one = &mut self.all[at];
                    one.standing = Standing::Refused(why.clone());
                    one.local = true;
                    self.changes += 1;
                    self.keep(ctx);
                }
                ctx.tell(why);
            }
        }
    }

    /// The outbox has this now.
    pub fn outbox(&mut self, ctx: &mut Ctx<'_>, posted: &[Posted]) {
        let before: Vec<_> = self.all.iter().map(|one| one.standing.clone()).collect();
        let count = self.all.len();
        self.all.retain(|one| {
            let there = || posted.iter().any(|posted| posted.id == one.op);
            // One that isn't in there any more was given up, unless the server has it.
            one.is_out() || one.standing == Standing::New || there()
        });
        let mut changed = self.all.len() != count;
        for posted in posted {
            let standing = match &posted.failed {
                Some(why) => Standing::Refused(why.clone()),
                None => Standing::Waiting,
            };
            match self.all.iter_mut().find(|one| one.op == posted.id) {
                Some(one) if !one.is_out() => one.standing = standing,
                Some(_) => {}
                // It is just sent again as a new one.
                None if self.again.iter().any(|(_, old)| old.op == posted.id) => {}
                // From before a restart.
                None => {
                    if let Some(wish) = Wish::read(&posted.name, &posted.args) {
                        changed = true;
                        self.all
                            .push(Letter::new(posted.id.clone(), wish, standing));
                    }
                }
            }
        }
        if changed || self.all.iter().map(|one| &one.standing).ne(&before) {
            ctx.changed(Part::GitHub);
            ctx.changed(Part::Calendar);
        }
    }

    /// The server has taken an operation.
    pub fn done(&mut self, ctx: &mut Ctx<'_>, op: &Id, output: &Value) {
        let Some(one) = self.all.iter_mut().find(|one| one.op == *op) else {
            return;
        };
        let output = output.clone();
        one.sent = match one.wish.is_comment() {
            true => serde_json::from_value::<Id>(output).ok(),
            false => serde_json::from_value::<Write>(output)
                .ok()
                .map(|write| write.id),
        };
        one.standing = Standing::Sending;
        ask(ctx, one);
        ctx.changed(one.wish.part());
        self.keep(ctx);
    }

    /// The server says that something came of one.
    pub fn hear(&mut self, ctx: &mut Ctx<'_>, comment: bool, data: &Value) {
        let id = data["id"].as_str().and_then(Id::new);
        let Some(id) = id else { return };
        let known = self.all.iter_mut().find(|one| {
            let same = one.sent.as_ref() == Some(&id);
            same && one.wish.is_comment() == comment
        });
        match known {
            Some(one) => {
                one.tries = 0;
                ask(ctx, one);
            }
            None => {
                let ticket = question(ctx, comment, &id);
                self.strays.extend(ticket.map(|ticket| (ticket, comment)));
            }
        }
    }

    /// The connection is there again. Something may have been said meanwhile.
    pub fn online(&mut self, ctx: &mut Ctx<'_>) {
        for one in &mut self.all {
            if one.standing == Standing::Sending {
                one.tries = 0;
                ask(ctx, one);
            }
        }
    }

    /// When to ask once more what came of one. Not every end is heard, and a question can fail.
    pub fn wake(&self) -> Option<i64> {
        self.all.iter().filter_map(|one| one.again_at).min()
    }

    pub fn tick(&mut self, ctx: &mut Ctx<'_>) {
        let now = ctx.server;
        for one in &mut self.all {
            if one.again_at.is_some_and(|at| at <= now) {
                ask(ctx, one);
                if one.asking.is_none() {
                    one.later(now);
                }
            }
        }
    }

    /// Nothing if nobody asked this here.
    pub fn answered(
        &mut self,
        ctx: &mut Ctx<'_>,
        ticket: u64,
        answer: &Result<String, Failure>,
    ) -> Option<End> {
        if let Some(at) = self.strays.iter().position(|(own, _)| *own == ticket) {
            let (_, comment) = self.strays.remove(at);
            let what = match comment {
                true => "Your comment wasn’t sent",
                false => "Your change to the calendar wasn’t made",
            };
            match read(answer, comment) {
                Some(Said::Refused(why)) => ctx.tell(format!("{what}. {why}")),
                Some(Said::Unsure) => ctx.tell(UNSURE.to_owned()),
                Some(Said::Done) | None => {}
            }
            return Some(End::Open);
        }
        let at = self.all.iter().position(|one| one.asking == Some(ticket))?;
        let one = &mut self.all[at];
        one.asking = None;
        ctx.changed(one.wish.part());
        let comment = one.wish.is_comment();
        let came = match answer {
            // The server forgets them after a while, and with the connection.
            Err(failure) if failure.code == Code::NotFound => Some(Said::Unsure),
            _ => read(answer, comment),
        };
        let end = match came {
            None => {
                one.later(ctx.server);
                return Some(End::Open);
            }
            Some(Said::Done) => End::Look(Box::new(self.all.remove(at).wish)),
            Some(Said::Unsure) => {
                let why = if comment { UNSURE } else { UNSURE_EVENT };
                ctx.tell(format!("{}: {why}", one.wish.words()));
                one.standing = Standing::Refused(why.into());
                self.changes += 1;
                End::Look(Box::new(one.wish.clone()))
            }
            Some(Said::Refused(why)) => {
                ctx.tell(format!("{} didn’t work. {why}", one.wish.words()));
                one.standing = Standing::Refused(why);
                self.changes += 1;
                End::Open
            }
        };
        self.keep(ctx);
        Some(end)
    }

    /// `account` is the GitHub account that is connected now. Whoever sends a comment again does it
    /// with that one.
    pub fn try_again(&mut self, ctx: &mut Ctx<'_>, op: &Id, account: Option<&str>) {
        let refused = |one: &Letter| one.op == *op && matches!(one.standing, Standing::Refused(_));
        let Some(at) = self.all.iter().position(refused) else {
            return;
        };
        let mut wish = self.all[at].wish.clone();
        if let (Wish::Comment { account: own, .. }, Some(now)) = (&mut wish, account) {
            now.clone_into(own);
        }
        if self.all[at].is_out() || wish != self.all[at].wish {
            // This is a new one. The old one stays on the device until the outbox has that.
            let Some(new) = self.post(ctx, wish, None) else {
                return ctx.tell(NOT_NOW);
            };
            let old = self.all.remove(at);
            self.again.push((new, old));
            self.changes += 1;
            return;
        }
        let one = self.all.remove(at);
        ctx.changed(one.wish.part());
        ctx.step.orders.push(Order::Again(op.clone()));
    }

    pub fn give_up(&mut self, ctx: &mut Ctx<'_>, op: &Id) {
        let refused = |one: &Letter| one.op == *op && matches!(one.standing, Standing::Refused(_));
        let Some(at) = self.all.iter().position(refused) else {
            return;
        };
        let one = self.all.remove(at);
        ctx.changed(one.wish.part());
        if !one.is_out() {
            ctx.step.orders.push(Order::GiveUp(op.clone()));
        } else {
            self.changes += 1;
            self.keep(ctx);
        }
    }
}

fn question(ctx: &mut Ctx<'_>, comment: bool, id: &Id) -> Option<u64> {
    let id = id.clone();
    match comment {
        true => ctx.ask(&GetSent { id }),
        false => ctx.ask(&GetWrite { id }),
    }
}

fn ask(ctx: &mut Ctx<'_>, one: &mut Letter) {
    one.again_at = None;
    if let Some(id) = &one.sent {
        one.asking = question(ctx, one.wish.is_comment(), id);
    }
}

enum Said {
    Done,
    Refused(String),
    /// Nobody will find out any more.
    Unsure,
}

/// Nothing as long as it is on its way.
fn read(answer: &Result<String, Failure>, comment: bool) -> Option<Said> {
    if comment {
        return match parse(answer).ok()? {
            Sent::Sending => None,
            Sent::Sent { .. } => Some(Said::Done),
            Sent::Failed { message } => Some(Said::Refused(message)),
            Sent::Unsure => Some(Said::Unsure),
        };
    }
    match parse(answer).ok()? {
        Written::Sending => None,
        Written::Done => Some(Said::Done),
        Written::Failed { message } => Some(Said::Refused(message)),
    }
}
