//! Changes that go to GitHub or Google. They go through the outbox to the server, which hands
//! them on and says later what came of it. Until then nobody may think that they are done.
//!
//! The outbox has a letter until the server takes it. After that it is kept here, because GitHub
//! or Google can still refuse it, and nobody else has the words then.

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
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Ctx, Order, Part,
    cabinet::{Came, Job},
    loaded::parse,
};

/// Those that the server has taken, on the device.
pub(crate) const KEPT: &str = "connections.letters";
const UNSURE_EVENT: &str = "Nobody knows any more whether this change arrived. Look in Google \
    Calendar before you send it again.";
const NOT_NOW: &str = "This device can’t do that right now. Try again.";

/// What someone wants to change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Wish {
    Comment {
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
                repository,
                number,
                body,
            } => {
                let one = SendComment {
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
                draft,
                notify,
                reach,
                at,
            } => {
                let one = Update {
                    calendar,
                    event,
                    version,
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
                notify,
                reach,
                at,
                ..
            } => {
                let one = Delete {
                    calendar,
                    event,
                    version,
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
    asking: Option<u64>,
}

impl Letter {
    /// The server took it, and the service didn't. Only this device has the words.
    fn is_only_here(&self) -> bool {
        self.sent.is_some() && matches!(self.standing, Standing::Refused(_))
    }
}

/// One that the server has taken, as the device keeps it.
#[derive(Serialize, Deserialize)]
struct Kept {
    op: Id,
    wish: Wish,
    sent: Id,
    /// Why, if it was refused. Otherwise it is on its way.
    refused: Option<String>,
}

/// Whether something in what the device has under [`KEPT`] was refused.
pub(crate) fn has_refused(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    // What can't be read can have some.
    let Ok(all) = serde_json::from_str::<Vec<Kept>>(text) else {
        return true;
    };
    all.iter().any(|one| one.refused.is_some())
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

    fn keep(&self, ctx: &mut Ctx<'_>) {
        if !self.known {
            return;
        }
        let all = self.all.iter().chain(self.again.iter().map(|(_, one)| one));
        let all: Vec<Kept> = all
            .filter_map(|one| {
                Some(Kept {
                    op: one.op.clone(),
                    wish: one.wish.clone(),
                    sent: one.sent.clone()?,
                    refused: match &one.standing {
                        Standing::Refused(why) => Some(why.clone()),
                        _ => None,
                    },
                })
            })
            .collect();
        let text = if all.is_empty() {
            String::new()
        } else {
            serde_json::to_string(&all).unwrap_or_default()
        };
        ctx.step.jobs.push(Job::write(KEPT, text));
    }

    /// What the device had at the start.
    pub fn came(&mut self, ctx: &mut Ctx<'_>, came: &Came) {
        let Came::Found(text) = came else { return };
        if std::mem::replace(&mut self.known, true) {
            return;
        }
        let kept = serde_json::from_str::<Vec<Kept>>(text).unwrap_or_default();
        for one in kept {
            // The outbox can still have it, if the app ended at that very moment.
            self.all.retain(|own| own.op != one.op);
            let mut letter = Letter {
                op: one.op,
                wish: one.wish,
                standing: one.refused.map_or(Standing::Sending, Standing::Refused),
                sent: Some(one.sent),
                asking: None,
            };
            if letter.standing == Standing::Sending {
                ask(ctx, &mut letter);
            }
            ctx.changed(letter.wish.part());
            self.all.push(letter);
        }
        self.changes += 1;
        self.keep(ctx);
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

    pub fn post(&mut self, ctx: &mut Ctx<'_>, wish: Wish) -> Option<Id> {
        let op = ctx.accounts.new_id()?;
        let (name, args) = wish.command()?;
        ctx.step.orders.push(Order::Post(Posting {
            id: op.clone(),
            stream: ctx.own(),
            name: name.into(),
            args,
            draft: None,
        }));
        ctx.changed(wish.part());
        self.all.push(Letter {
            op: op.clone(),
            wish,
            standing: Standing::New,
            sent: None,
            asking: None,
        });
        Some(op)
    }

    /// Whether this device has it now.
    pub fn written(&mut self, ctx: &mut Ctx<'_>, op: &Id, result: Result<(), String>) {
        // The outbox has the words now, or the refused one comes back.
        if let Some(at) = self.again.iter().position(|(new, _)| new == op) {
            let (_, old) = self.again.remove(at);
            if result.is_err() {
                self.all.push(old);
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
                self.all.remove(at);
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
            one.sent.is_some() || one.standing == Standing::New || there()
        });
        let mut changed = self.all.len() != count;
        for posted in posted {
            let standing = match &posted.failed {
                Some(why) => Standing::Refused(why.clone()),
                None => Standing::Waiting,
            };
            match self.all.iter_mut().find(|one| one.op == posted.id) {
                Some(one) if one.sent.is_none() => one.standing = standing,
                Some(_) => {}
                // From before a restart.
                None => {
                    if let Some(wish) = Wish::read(&posted.name, &posted.args) {
                        changed = true;
                        self.all.push(Letter {
                            op: posted.id.clone(),
                            wish,
                            standing,
                            sent: None,
                            asking: None,
                        });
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
            Some(one) => ask(ctx, one),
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
                ask(ctx, one);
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
            None => return Some(End::Open),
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

    pub fn try_again(&mut self, ctx: &mut Ctx<'_>, op: &Id) {
        let refused = |one: &Letter| one.op == *op && matches!(one.standing, Standing::Refused(_));
        let Some(at) = self.all.iter().position(refused) else {
            return;
        };
        if self.all[at].sent.is_some() {
            // The outbox is done with it, so this is a new one. The old one stays on the device
            // until the outbox has that.
            let wish = self.all[at].wish.clone();
            let Some(new) = self.post(ctx, wish) else {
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
        if one.sent.is_none() {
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
