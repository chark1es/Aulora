//! Changes that go to GitHub or Google. They go through the outbox to the server, which hands
//! them on and says later what came of it. Until then nobody may think that they are done.

use aulora_api::{
    Command, Failure, Id,
    calendar::{Create, Delete, Draft, GetWrite, Update, Write, Written},
    github::{GetSent, SendComment, Sent},
};
use aulora_client_chat::outbox::{Posted, Posting};
use aulora_client_connections::github::UNSURE;
use serde_json::Value;

use crate::{Ctx, Order, Part, loaded::parse};

/// What someone wants to change.
#[derive(Clone, Debug, PartialEq)]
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
    },
    Delete {
        calendar: Id,
        event: String,
        version: String,
        /// For the words, because the event is gone then.
        title: String,
        notify: bool,
    },
}

impl Wish {
    /// Reads what the outbox has. The title of a deleted event isn't in there.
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
            } => {
                let one = Update {
                    calendar,
                    event,
                    version,
                    draft,
                    notify,
                };
                (Update::NAME, serde_json::to_value(one))
            }
            Self::Delete {
                calendar,
                event,
                version,
                notify,
                ..
            } => {
                let one = Delete {
                    calendar,
                    event,
                    version,
                    notify,
                };
                (Delete::NAME, serde_json::to_value(one))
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

    /// What it is, in words, such as "Changing “Standup”".
    pub fn words(&self) -> String {
        let named = |what: &str, title: &str| match title.trim() {
            "" => format!("{what} an event"),
            title => format!("{what} “{title}”"),
        };
        match self {
            Self::Comment {
                repository, number, ..
            } => format!("Commenting on {repository}#{number}"),
            Self::Create { draft, .. } => named("Creating", &draft.title),
            Self::Update { draft, .. } => named("Changing", &draft.title),
            Self::Delete { title, .. } => named("Deleting", title),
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
}

impl Letters {
    pub fn all(&self) -> &[Letter] {
        &self.all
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
                Some(Came::Refused(why)) => ctx.tell(format!("{what}. {why}")),
                Some(Came::Unsure) => ctx.tell(UNSURE.to_owned()),
                Some(Came::Done) | None => {}
            }
            return Some(End::Open);
        }
        let at = self.all.iter().position(|one| one.asking == Some(ticket))?;
        let one = &mut self.all[at];
        one.asking = None;
        ctx.changed(one.wish.part());
        match read(answer, one.wish.is_comment()) {
            None => Some(End::Open),
            Some(Came::Done) => Some(End::Look(Box::new(self.all.remove(at).wish))),
            Some(Came::Unsure) => {
                ctx.tell(format!("{}: {UNSURE}", one.wish.words()));
                one.standing = Standing::Refused(UNSURE.into());
                Some(End::Look(Box::new(one.wish.clone())))
            }
            Some(Came::Refused(why)) => {
                ctx.tell(format!("{} didn’t work. {why}", one.wish.words()));
                one.standing = Standing::Refused(why);
                Some(End::Open)
            }
        }
    }

    pub fn try_again(&mut self, ctx: &mut Ctx<'_>, op: &Id) {
        let refused = |one: &Letter| one.op == *op && matches!(one.standing, Standing::Refused(_));
        let Some(at) = self.all.iter().position(refused) else {
            return;
        };
        let one = self.all.remove(at);
        if one.sent.is_some() {
            // The outbox is done with it, so this is a new one.
            self.post(ctx, one.wish);
            return;
        }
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

enum Came {
    Done,
    Refused(String),
    /// Nobody will find out any more.
    Unsure,
}

/// Nothing as long as it is on its way.
fn read(answer: &Result<String, Failure>, comment: bool) -> Option<Came> {
    if comment {
        return match parse(answer).ok()? {
            Sent::Sending => None,
            Sent::Sent { .. } => Some(Came::Done),
            Sent::Failed { message } => Some(Came::Refused(message)),
            Sent::Unsure => Some(Came::Unsure),
        };
    }
    match parse(answer).ok()? {
        Written::Sending => None,
        Written::Done => Some(Came::Done),
        Written::Failed { message } => Some(Came::Refused(message)),
    }
}
