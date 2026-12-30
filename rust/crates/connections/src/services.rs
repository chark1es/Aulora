//! Everything of one account together.

use std::{
    collections::BTreeSet,
    hash::{DefaultHasher, Hash, Hasher},
};

use aulora_account::{Accounts, Now, Once, Standing, Told, is_unclear};
use aulora_api::{
    Code, Command, Failure, Id,
    calendar::{Refresh, Select},
    connections::{Access, Service},
    github::{RefreshQueue, ShareLink, UnshareLink},
    identity::Return,
    meetings::{
        AdmitEarly, AdmitWaiting, CancelMeeting, CopyMeeting, CreateMeeting, DeclineWaiting,
        LockMeeting, NoteOfMeeting, UpdateMeeting,
    },
};
use aulora_api_client::{Link, News};
use aulora_client_chat::outbox::Posted;
use aulora_client_connections::{
    calendar::Key,
    github::check,
    meeting::{Form, STREAM},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{
    Agenda, Back, Ctx, GitHub, Goal, Guests, Letter, Linked, Links, Making, Meetings, Part, Say,
    Shown, Step, Subject, Transcripts, Wish,
    authors::{self, Authors},
    cabinet::{Came, Job, LETTERS, Place},
    drafts::{Drafts, Release},
    github::Look,
    letters::{End, Letters},
};

const WORKSPACE: &str = "workspace";
const NO_ID: &str = "This device can’t do that right now. Try again.";
const BUSY: &str = "What you sent before this is still being saved. Try again in a moment.";
const NO_GITHUB: &str = "Connect your GitHub account first. What you wrote stays here.";
const OTHER_GITHUB: &str = "Another GitHub account is connected by now. Look at your comment again, and \
                            send it once more.";
const NO_CALENDAR: &str =
    "There is no calendar to put it in. Connect Google Calendar and allow changes first.";
/// How the names of the drafts for comments begin.
const COMMENT: &str = "comment.";
/// The name of the draft for a meeting, in every client.
const MEETING: &str = "meeting";
const UNSTORED: &str = "Your meeting hasn’t left yet, because this device can’t store it right now. It \
                        leaves by itself once that works.";
const UNANSWERED: &str = "The server didn’t answer. Try again. The meeting won’t be planned twice.";
const TOO_OLD: &str = "Aulora doesn’t know whether your meeting was planned. Look at the meetings \
                       before you plan it again. What you wrote is still in the form.";

/// Whether an author has shown a link to others in a conversation, or took that back.
fn is_shared(stream: &str, kind: &str) -> bool {
    kind == "github" && stream.starts_with("chat:")
}

/// A change of which only the result matters.
struct Act {
    op: Id,
    part: Part,
    /// What to read again when it is done.
    then: Then,
    /// The draft that it came from. It goes once the server has everything that was sent from it.
    draft: Option<Written>,
    /// It may happen only once, and leaves when the device has it.
    waits: Option<Once>,
}

/// What the device has of a new meeting from the press until a clear answer, beside its draft.
#[derive(Serialize, Deserialize)]
struct Leaving {
    once: Once,
    /// What the draft was. Whatever is different since then is a change of the meeting.
    text: String,
}

/// Where that is, for the draft with this name.
fn leaving_draft(draft: &str) -> String {
    format!("{draft}.once")
}

/// A draft from which something was sent, and what was in it then.
#[derive(Clone)]
struct Written {
    name: String,
    text: String,
    /// It makes a meeting. Whatever is typed meanwhile is about that one once it is there.
    is_new: bool,
    /// Something else that was sent from it was refused, so all of it stays.
    stays: bool,
}

/// The draft of a new meeting that is there by now, with its ID and what it was made of. The draft of
/// every client has all three under these names, so that saving it once more changes that meeting and
/// makes no second one. Nothing if the draft is for another place by now: then it is another meeting,
/// and what was written for it may not go into this one.
fn made(text: &str, sent: &str, id: &Value) -> Option<String> {
    const MEETING: &str = "of";
    let read = |text| serde_json::from_str::<Map<String, Value>>(text).ok();
    let form = |draft: &Map<String, Value>| Form::deserialize(draft.get("form")?).ok();
    let (mut draft, sent) = (read(text)?, read(sent)?);
    let is_known = draft.get(MEETING).is_some_and(|of| !of.is_null());
    if is_known || !id.is_string() {
        return None;
    }
    let was = form(&draft)?.since(&form(&sent)?)?;
    draft.insert(MEETING.to_owned(), id.clone());
    draft.insert("was".to_owned(), serde_json::to_value(was).ok()?);
    serde_json::to_string(&draft).ok()
}

#[derive(PartialEq)]
pub(crate) enum Then {
    /// A stream says what is new.
    Nothing,
    Calendar,
    /// The server says whether there is a calendar for the copy.
    Copy,
    /// The links for guests.
    Links,
    /// The transcripts that someone reads.
    Transcript,
    /// What others see of the links in this message.
    Offer(Id),
    /// Its form shows what came of it, and looks with [`Services::ended`].
    Form,
    /// The same, but it went again by itself, and maybe nobody has the form open.
    Later,
}

/// One for each account.
///
/// Every call takes the accounts and the time, and returns what to do. Views read what they
/// show from the parts.
pub struct Services {
    number: u64,
    me: Id,
    online: bool,
    /// What the device was asked for, and hasn't said yet.
    reads: usize,
    links: Links,
    github: GitHub,
    linked: Linked,
    /// The forms for cards, one for each link.
    making: Vec<Making>,
    agenda: Agenda,
    meetings: Meetings,
    pub(crate) guests: Guests,
    pub(crate) transcripts: Transcripts,
    letters: Letters,
    drafts: Drafts,
    authors: Authors,
    /// What the device couldn't say, until it can.
    unread: BTreeSet<String>,
    /// When to ask it again, and how often somebody has.
    reread: Option<i64>,
    tries: u32,
    acts: Vec<Act>,
    /// The new meeting that is there, while the device doesn't surely have what that means for its
    /// draft. Until then its record stays, or the next start takes the draft for another one.
    over: Option<Id>,
    /// The one of which somebody has heard that it waits for the device.
    stuck: Option<Id>,
    /// How changes of meetings ended, until their form has looked.
    ended: Vec<(Id, Result<Value, Failure>)>,
}

impl Services {
    /// For the account with this number, which belongs to `me`. `back` is how the browser
    /// comes back to this app.
    pub fn new(
        accounts: &mut Accounts,
        number: u64,
        me: Id,
        back: Return,
        now: Now,
    ) -> (Self, Step) {
        let mut this = Self {
            number,
            me,
            online: false,
            reads: 0,
            links: Links::new(back),
            github: GitHub::default(),
            linked: Linked::default(),
            making: vec![],
            agenda: Agenda::new(now.unix),
            meetings: Meetings::default(),
            guests: Guests::default(),
            transcripts: Transcripts::default(),
            letters: Letters::default(),
            drafts: Drafts::default(),
            authors: Authors::default(),
            unread: BTreeSet::new(),
            reread: None,
            tries: 0,
            acts: vec![],
            over: None,
            stuck: None,
            ended: vec![],
        };
        let step = this.act(accounts, now, |this, ctx| {
            this.links.begin(ctx);
            this.drafts.begin(ctx);
            Authors::begin(ctx);
            this.letters.begin(ctx);
            this.agenda.begin(ctx);
            this.meetings.begin(ctx);
            let account = ctx.accounts.account(ctx.number);
            if account.is_some_and(|account| account.is_online()) {
                this.online(ctx);
            }
        });
        (this, step)
    }

    pub fn links(&self) -> &Links {
        &self.links
    }

    /// The device is still looking what it has. Until it is done, nobody knows whether what is
    /// missing needs a connection.
    pub fn is_reading(&self) -> bool {
        self.reads > 0
    }

    pub fn github(&self) -> &GitHub {
        &self.github
    }

    /// What is under messages.
    pub fn linked(&self) -> &Linked {
        &self.linked
    }

    /// The form for a card from this link, after [`Services::open_making`]. Nothing once
    /// another tab has begun one for something else.
    pub fn making(&self, url: &str) -> Option<&Making> {
        self.making.iter().find(|making| making.url() == url)
    }

    pub fn calendar(&self) -> &Agenda {
        &self.agenda
    }

    pub fn meetings(&self) -> &Meetings {
        &self.meetings
    }

    /// Comments and changes of events that aren't done, or that were refused.
    pub fn letters(&self) -> &[Letter] {
        self.letters.all()
    }

    /// Without a connection, everything is as old as it says.
    pub fn is_online(&self) -> bool {
        self.online
    }

    /// Runs one call and collects what comes of it.
    pub(crate) fn act(
        &mut self,
        accounts: &mut Accounts,
        now: Now,
        call: impl FnOnce(&mut Self, &mut Ctx<'_>),
    ) -> Step {
        let account = accounts.account(self.number);
        let server = account.and_then(|account| account.server_time(now.ticks));
        let mut ctx = Ctx {
            number: self.number,
            me: self.me.clone(),
            now,
            server: server.unwrap_or(now.unix),
            step: Step::default(),
            accounts,
        };
        call(self, &mut ctx);
        let (server, mut step) = (ctx.server, ctx.step);
        self.reads += step.jobs.iter().filter(|job| job.is_read()).count();
        let wakes = [
            self.links.wake(server),
            self.agenda.wake(server),
            self.meetings.wake(server),
            self.guests.wake(server, self.online),
            self.transcripts.wake(server),
            self.letters.wake().filter(|_| self.online),
            self.reread,
        ];
        let next = wakes.into_iter().flatten().min();
        // A bit later than the moment itself, so that it is over then.
        step.wake = next.map(|at| (at - server).max(0).unsigned_abs() + 50);
        step
    }

    /// For a call that changes nothing. An empty step would turn off the timer that reminders
    /// and doors wait for.
    fn nothing(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        self.act(accounts, now, |_, _| {})
    }

    fn online(&mut self, ctx: &mut Ctx<'_>) {
        self.online = true;
        self.links.refresh(ctx);
        self.meetings.follow(ctx);
        self.github.online(ctx);
        self.linked.online(ctx);
        self.agenda.refresh(ctx);
        self.letters.online(ctx);
        // The server allows the store again now.
        self.tries = 0;
        self.read_again(ctx);
        self.guests.again(ctx);
        self.transcripts.online(ctx);
        self.leave(ctx);
        self.resume(ctx);
        ctx.changed(Part::Links);
    }

    /// Tells the others whose content they have.
    fn spread(&mut self, ctx: &mut Ctx<'_>) {
        if self.links.all().get().is_none() {
            return;
        }
        let id = |service| self.links.active(service).and_then(|one| one.id.clone());
        let (github, calendar) = (id(Service::Github), id(Service::GoogleCalendar));
        self.github.whose(ctx, github.as_ref());
        self.linked.whose(ctx, github.as_ref());
        if github.is_none() {
            self.end_making(ctx);
        }
        self.agenda.whose(ctx, calendar.as_ref());
    }

    /// Whether [`Services::told`] would do anything with this. An app can leave the rest out,
    /// such as everything about conversations.
    pub fn concerns(&self, told: &Told) -> bool {
        let news = match told {
            Told::Returned { .. } => return true,
            Told::Answer { number, .. } => return *number == self.number,
            Told::News { number, news } if *number == self.number => news,
            _ => return false,
        };
        match news {
            News::Welcome { .. } | News::Link(_) => true,
            News::Event { stream, kind, .. } if is_shared(stream, kind) => true,
            News::Snapshot { stream, .. }
            | News::Event { stream, .. }
            | News::Ready { stream }
            | News::Delayed { stream, .. }
            | News::Closed { stream, .. } => {
                let own = stream.strip_prefix("user:");
                let mut making = self.making.iter();
                let ours = stream == WORKSPACE
                    || stream == STREAM
                    || Transcripts::hears(stream)
                    || making.any(|making| making.hears(stream));
                ours || own == Some(self.me.as_str())
            }
            News::Done { op, .. } | News::Failed { op, .. } => {
                self.acts.iter().any(|act| act.op == *op)
                    || self.letters.all().iter().any(|one| one.op == *op)
                    || self.links.knows(op)
                    || self.meetings.knows(op)
                    || self.guests.knows(op)
            }
            _ => false,
        }
    }

    /// What [`Accounts::told`] said. What isn't about this account changes nothing.
    pub fn told(&mut self, accounts: &mut Accounts, told: &Told, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| match told {
            Told::News { number, news } if *number == this.number => {
                this.hear(ctx, news);
                this.forget_outside(ctx);
            }
            Told::Answer {
                number,
                ticket,
                answer,
            } if *number == this.number => this.answered(ctx, *ticket, answer),
            // It names no account, so only the visit tells whose it is.
            Told::Returned { address } => this.links.returned(ctx, address),
            _ => {}
        })
    }

    /// What this person wrote for a workspace goes with their place in it. The streams say so
    /// only to whoever follows them, and not after it happened while the app was closed.
    fn forget_outside(&mut self, ctx: &mut Ctx<'_>) {
        let account = ctx.accounts.account(ctx.number);
        if account.is_some_and(|own| own.lists.standing() == Standing::Outside) {
            self.end_making(ctx);
            self.drafts.forget(ctx);
            self.authors.retain(ctx, |_| false);
            self.letters.forget(ctx);
            self.acts.retain(|act| act.waits.is_none());
            self.over = None;
        }
    }

    fn hear(&mut self, ctx: &mut Ctx<'_>, news: &News) {
        match news {
            News::Welcome { .. } => self.online(ctx),
            News::Link(link) if self.online && *link != Link::Online => {
                self.online = false;
                self.meetings.offline(ctx);
                self.transcripts.offline(ctx);
                ctx.changed(Part::Links);
            }
            News::Event {
                stream, kind, data, ..
            } if *stream == ctx.own() => {
                let data = data.as_ref().unwrap_or(&Value::Null);
                match kind.as_str() {
                    "connection" => self.links.refresh(ctx),
                    "github.queue" => self.github.refresh(ctx),
                    "github.comment" => self.letters.hear(ctx, true, data),
                    "calendar" => self.agenda.refresh(ctx),
                    "calendar.write" => self.letters.hear(ctx, false, data),
                    _ => {}
                }
            }
            News::Event {
                stream, kind, data, ..
            } if is_shared(stream, kind) => {
                let message = data.as_ref().and_then(|data| data["message"].as_str());
                if let Some(message) = message.and_then(Id::new) {
                    self.linked.changed(ctx, &message);
                }
            }
            // Meetings may have been turned on, or this person was let into the workspace.
            News::Snapshot { stream, .. } | News::Event { stream, .. } if stream == WORKSPACE => {
                self.meetings.follow(ctx);
                if self.links.all().problem().is_some() {
                    self.links.refresh(ctx);
                }
            }
            News::Closed { stream, .. } if stream == WORKSPACE => {
                // Someone who left can still disconnect, and see nothing else.
                self.github.whose(ctx, None);
                self.linked.close(ctx);
                self.end_making(ctx);
                self.agenda.whose(ctx, None);
                self.meetings.close(ctx);
                self.guests.close(ctx);
                self.transcripts.close(ctx);
                self.links.refresh(ctx);
            }
            News::Done { op, output } => {
                self.letters.done(ctx, op, output);
                self.done(ctx, op, Ok(output));
            }
            News::Failed { op, error } => self.done(ctx, op, Err(error)),
            _ => {}
        }
        self.meetings.hear(ctx, news);
        self.transcripts.hear(ctx, news);
        for making in &mut self.making {
            making.hear(ctx, news);
        }
        match news {
            News::Event {
                stream, kind, data, ..
            } if stream == STREAM => {
                let data = data.as_ref().unwrap_or(&Value::Null);
                if !self.guests.hear(ctx, kind, data) {
                    self.guests.follow(ctx, &self.meetings.hosted_calls());
                }
            }
            News::Snapshot { stream, .. } if stream == STREAM => {
                self.guests.follow(ctx, &self.meetings.hosted_calls());
            }
            News::Closed { stream, .. } if stream == STREAM => self.guests.close(ctx),
            _ => {}
        }
    }

    fn done(&mut self, ctx: &mut Ctx<'_>, op: &Id, result: Result<&Value, &Failure>) {
        if self.links.done(ctx, op, result.map(drop))
            || self.meetings.done(ctx, op, result)
            || self.guests.done(ctx, op, result.map(drop))
        {
            return;
        }
        let Some(at) = self.acts.iter().position(|act| act.op == *op) else {
            return;
        };
        let act = self.acts.remove(at);
        match (result, act.then) {
            (_, then @ (Then::Form | Then::Later)) => {
                let mut result = result.cloned().map_err(Clone::clone);
                // Also if the form is closed by now. Otherwise somebody would send it twice.
                if let Some(draft) = &act.draft {
                    self.sent(ctx, draft, result.as_ref().ok());
                    self.is_over(ctx, &draft.name, &act.op, &mut result);
                }
                if let (Then::Later, Err(failure)) = (then, &result) {
                    ctx.tell(failure.message.clone());
                }
                self.ended.push((act.op, result));
            }
            (Err(failure), Then::Offer(message)) => ctx.step.says.push(Say::NotOffered {
                message,
                why: failure.message.clone(),
            }),
            (Err(failure), _) => ctx.tell(failure.message.clone()),
            (Ok(_), Then::Calendar) => self.agenda.refresh(ctx),
            (Ok(_), Then::Links) => self.guests.again(ctx),
            (Ok(_), Then::Transcript) => self.transcripts.refresh(ctx),
            (Ok(Value::Bool(false)), Then::Copy) => ctx.tell(NO_CALENDAR),
            (Ok(_), _) => {}
        }
        ctx.changed(act.part);
    }

    /// Something that was sent from this draft is over. `output` is what the server said, if it has
    /// done it.
    fn sent(&mut self, ctx: &mut Ctx<'_>, draft: &Written, output: Option<&Value>) {
        // Several can come from one, such as the parts of what somebody said.
        let mut has_more = false;
        for act in &mut self.acts {
            let own = act.draft.as_mut();
            if let Some(own) = own.filter(|own| own.name == draft.name) {
                has_more = true;
                own.stays |= output.is_none();
            }
        }
        let Some(output) = output.filter(|_| !has_more && !draft.stays) else {
            return;
        };
        let Some(now) = self.drafts.get(&draft.name) else {
            return;
        };
        // What was typed since then isn't there yet, so it stays.
        let next = if now == draft.text {
            Some(String::new())
        } else if draft.is_new {
            made(now, &draft.text, output)
        } else {
            None
        };
        if let Some(next) = next {
            self.drafts.typed(ctx, &draft.name, next);
        }
    }

    fn leaving(&self, draft: &str) -> Option<Leaving> {
        serde_json::from_str(self.drafts.get(&leaving_draft(draft))?).ok()
    }

    /// Writes down what may happen only once, which leaves after that.
    fn write_once(&mut self, ctx: &mut Ctx<'_>, draft: &str, leaving: Leaving, then: Then) {
        let text = serde_json::to_string(&leaving).unwrap_or_default();
        let Leaving { once, text: sent } = leaving;
        self.acts.push(Act {
            op: once.op.clone(),
            part: Part::Meetings,
            then,
            draft: Some(Written {
                name: draft.to_owned(),
                text: sent,
                is_new: true,
                stays: false,
            }),
            waits: Some(once),
        });
        self.drafts.typed(ctx, &leaving_draft(draft), text);
        ctx.changed(Part::Meetings);
        self.leave(ctx);
    }

    /// Sends what waited for the device, once that surely has it. Nobody says before that it wasn't
    /// sent: a write that didn't work can still be there after the next start, and is sent then.
    fn leave(&mut self, ctx: &mut Ctx<'_>) {
        for act in &mut self.acts {
            let (Some(once), Some(draft)) = (&act.waits, &act.draft) else {
                continue;
            };
            if !self.drafts.is_stored(&leaving_draft(&draft.name)) {
                continue;
            }
            if let Some(dos) = ctx.accounts.run(ctx.number, once, ctx.now) {
                ctx.step.dos.extend(dos);
                act.waits = None;
            }
        }
    }

    /// What became of a meeting that waits for the device.
    fn wait_for_device(&mut self, ctx: &mut Ctx<'_>) {
        let waits = self.acts.iter().find(|act| act.waits.is_some());
        let op = waits.map(|act| act.op.clone());
        if op.is_none() && self.over.is_none() {
            return;
        }
        if op.is_some() && op != self.stuck {
            ctx.tell(UNSTORED);
            self.stuck = op;
        }
        self.later(ctx);
    }

    /// Sends a meeting again that had no clear answer, such as because the app ended before it
    /// came. Somebody wanted it, and the server makes it only once.
    ///
    /// Not before its draft was read: the answer says what becomes of that.
    fn resume(&mut self, ctx: &mut Ctx<'_>) {
        let Some(leaving) = self.leaving(MEETING).filter(|_| self.online) else {
            return;
        };
        let is_over = self.over.as_ref() == Some(&leaving.once.op);
        if is_over || self.acts.iter().any(|act| act.op == leaving.once.op) {
            return;
        }
        self.drafts.open(ctx, MEETING);
        if self.drafts.get(MEETING).is_none() {
            return;
        }
        if leaving.once.is_old(ctx.server) {
            self.drafts
                .typed(ctx, &leaving_draft(MEETING), String::new());
            ctx.tell(TOO_OLD);
        } else {
            self.write_once(ctx, MEETING, leaving, Then::Later);
        }
    }

    /// After a clear answer, the next try is another one.
    fn is_over(
        &mut self,
        ctx: &mut Ctx<'_>,
        draft: &str,
        op: &Id,
        result: &mut Result<Value, Failure>,
    ) {
        if self
            .leaving(draft)
            .is_none_or(|leaving| leaving.once.op != *op)
        {
            return;
        }
        match result {
            Ok(_) => {
                self.over = Some(op.clone());
                self.settle(ctx);
            }
            Err(failure) if is_unclear(failure) => {
                if failure.code == Code::Unavailable {
                    failure.message = UNANSWERED.to_owned();
                }
            }
            Err(_) => self.drafts.typed(ctx, &leaving_draft(draft), String::new()),
        }
    }

    /// Forgets the record of a meeting that is there, once the device has the draft without it.
    fn settle(&mut self, ctx: &mut Ctx<'_>) {
        if self.over.is_some() && self.drafts.is_stored(MEETING) {
            self.over = None;
            self.drafts
                .typed(ctx, &leaving_draft(MEETING), String::new());
        }
    }

    fn answered(&mut self, ctx: &mut Ctx<'_>, ticket: u64, answer: &Result<String, Failure>) {
        if let Some(changed) = self.links.answered(ctx, ticket, answer) {
            if changed {
                self.spread(ctx);
            }
            return;
        }
        if let Some(end) = self.letters.answered(ctx, ticket, answer) {
            if let End::Look(wish) = end {
                match *wish {
                    Wish::Comment {
                        repository, number, ..
                    } => self.github.commented(ctx, &repository, number),
                    _ => self.agenda.refresh(ctx),
                }
            }
            return;
        }
        // Nobody else has asked, or nobody waits for it any more.
        let _ = self.github.answered(ctx, ticket, answer)
            || self.linked.answered(ctx, ticket, answer)
            || (self.making.iter_mut()).any(|making| making.answered(ctx, ticket, answer))
            || self.agenda.answered(ctx, ticket, answer)
            || self.meetings.answered(ctx, ticket, answer)
            || self.guests.answered(ctx, ticket, answer)
            || self.transcripts.answered(ctx, ticket, answer);
    }

    /// What came of jobs, in their order.
    pub fn back(&mut self, accounts: &mut Accounts, backs: Vec<Back>, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| {
            for Back { slot, came, place } in backs {
                let is_unread = matches!(came, Came::Unread { .. });
                if is_unread || matches!(came, Came::Found(_) | Came::All(..)) {
                    this.reads = this.reads.saturating_sub(1);
                }
                let is_letter = place == Place::Letters;
                let is_kept = Drafts::is_own(&slot) || slot == authors::SLOT;
                if is_unread && (is_letter || is_kept) {
                    this.unread.insert(slot.clone());
                    this.later(ctx);
                }
                if is_letter {
                    this.letters.came(ctx, &slot, came);
                    continue;
                }
                if slot == authors::SLOT {
                    this.authors.came(ctx, &came);
                    this.sweep_authors(ctx);
                    continue;
                }
                if Drafts::is_own(&slot) {
                    let is_found = matches!(came, Came::Found(_));
                    let is_lost = matches!(came, Came::Lost);
                    this.drafts.came(ctx, &slot, came);
                    // The outbox can have taken a comment at the very end of the last run.
                    this.sweep_authors(ctx);
                    this.leave(ctx);
                    this.settle(ctx);
                    if is_lost {
                        this.wait_for_device(ctx);
                    }
                    if is_found {
                        this.resume(ctx);
                    }
                    continue;
                }
                // All the others only have what the server says again.
                let came = match came {
                    Came::Unread { .. } => Came::Found(String::new()),
                    came => came,
                };
                if this.links.came(ctx, &slot, &came) {
                    this.spread(ctx);
                }
                this.github.came(ctx, &slot, &came);
                this.agenda.came(ctx, &slot, &came);
                this.meetings.came(ctx, &slot, &came);
            }
            // The server can have been faster than the disk.
            this.forget_outside(ctx);
        })
    }

    pub fn tick(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.links.tick(ctx);
            this.agenda.tick(ctx);
            this.meetings.tick(ctx);
            this.transcripts.tick(ctx);
            if this.online {
                this.letters.tick(ctx);
                this.guests.tick(ctx);
            }
            if this.reread.is_some_and(|at| at <= ctx.server) {
                this.read_again(ctx);
            }
            ctx.changed(Part::Guests);
        })
    }

    // The outbox of the account.

    /// Whether the device has an [`Order::Post`](crate::Order::Post) now.
    pub fn written(
        &mut self,
        accounts: &mut Accounts,
        op: &Id,
        result: Result<(), String>,
        now: Now,
    ) -> Step {
        self.act(accounts, now, |this, ctx| {
            let is_back = this.drafts.ended(ctx, op, result.is_ok());
            this.sweep_authors(ctx);
            this.letters
                .written(ctx, op, result, is_back.unwrap_or_default());
        })
    }

    /// Everything that the outbox has, after a start and whenever that is different.
    pub fn outbox(&mut self, accounts: &mut Accounts, posted: &[Posted], now: Now) -> Step {
        self.act(accounts, now, |this, ctx| this.letters.outbox(ctx, posted))
    }

    /// Sends a refused comment or change once more. A comment keeps the GitHub account that it was
    /// written with.
    pub fn try_again(&mut self, accounts: &mut Accounts, op: &Id, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.letters.try_again(ctx, op, None);
        })
    }

    /// The name of the GitHub account that is connected now, if this comment was written with
    /// another one. Then it can't be sent again as it is. Offer [`Services::send_as`] with this
    /// name in its words, because everybody sees who has written it.
    pub fn other_author(&self, letter: &Letter) -> Option<&str> {
        let Wish::Comment { account, .. } = &letter.wish else {
            return None;
        };
        let now = self.links.active(Service::Github)?.account.as_ref()?;
        (now.id != *account).then_some(now.name.as_str())
    }

    /// Sends a refused comment with the GitHub account that is connected now. `name` is the one that
    /// the person has read: if it is another one by now, nothing leaves.
    pub fn send_as(&mut self, accounts: &mut Accounts, op: &Id, name: &str, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| {
            let account = this.links.active(Service::Github);
            let account = account.and_then(|one| one.account.as_ref());
            if let Some(account) = account.filter(|account| account.name == name) {
                this.letters.try_again(ctx, op, Some(account.id.as_str()));
            }
        })
    }

    /// Forgets a refused one.
    pub fn give_up(&mut self, accounts: &mut Accounts, op: &Id, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| this.letters.give_up(ctx, op))
    }

    // Connecting.

    /// Goes to the browser to connect an account.
    pub fn connect(
        &mut self,
        accounts: &mut Accounts,
        service: Service,
        access: Access,
        now: Now,
    ) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.links.go(ctx, Goal::Connect(service, access), None);
        })
    }

    /// An owner goes to the browser to register a GitHub App, for an organization or for
    /// their own account. It needs a recent proof of who they are.
    pub fn register_app(
        &mut self,
        accounts: &mut Accounts,
        organization: Option<String>,
        now: Now,
    ) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.links.go(ctx, Goal::App, organization);
        })
    }

    /// Yes, this is the right account.
    pub fn agree(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| this.links.agree(ctx))
    }

    /// No, or the person doesn't go on with the browser.
    pub fn cancel(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| this.links.cancel(ctx))
    }

    /// `reviewed` is only for Google Drive: the links of [`Links::affected`] that the person
    /// was shown before.
    pub fn disconnect(
        &mut self,
        accounts: &mut Accounts,
        service: Service,
        reviewed: Vec<String>,
        now: Now,
    ) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.links.disconnect(ctx, service, reviewed);
        })
    }

    /// Before someone disconnects Google Drive: which files that ends.
    pub fn open_affected(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| this.links.open_affected(ctx))
    }

    /// For an owner: how each service is set up.
    pub fn open_setup(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| this.links.open_setup(ctx))
    }

    pub fn remove_app(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| this.links.remove_app(ctx))
    }

    /// Reads the connections again.
    pub fn refresh_links(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| this.links.refresh(ctx))
    }

    // GitHub. A view calls these when it appears. What was read within the last minute isn't
    // read again, unless `again` says so.

    pub fn sync_queue(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        self.simple(accounts, now, &RefreshQueue {}, Part::GitHub, Then::Nothing)
    }

    /// These messages are drawn, or have other words now. Nothing is asked about those without
    /// a link to GitHub.
    pub fn see_messages(
        &mut self,
        accounts: &mut Accounts,
        messages: &[(Id, String)],
        now: Now,
    ) -> Step {
        self.act(accounts, now, |this, ctx| this.linked.see(ctx, messages))
    }

    /// Someone wants to show others what a link in their message leads to.
    /// [`Say::Offer`](crate::Say::Offer) has what to ask them first.
    pub fn offer_link(
        &mut self,
        accounts: &mut Accounts,
        message: Id,
        url: &str,
        now: Now,
    ) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.linked.offer(ctx, message, url);
        })
    }

    /// The person has read the question. With a yes, everyone who can read the message sees
    /// what the question said.
    pub fn answer_offer(&mut self, accounts: &mut Accounts, yes: bool, now: Now) -> Step {
        let offered = self.linked.offered().filter(|_| yes);
        let Some((message, preview)) = offered else {
            return self.nothing(accounts, now);
        };
        let then = Then::Offer(message.clone());
        let share = ShareLink { message, preview };
        self.simple(accounts, now, &share, Part::Cards, then)
    }

    /// Hides it from the others again.
    pub fn hide_link(
        &mut self,
        accounts: &mut Accounts,
        message: Id,
        url: String,
        now: Now,
    ) -> Step {
        let then = Then::Offer(message.clone());
        let hide = UnshareLink { message, url };
        self.simple(accounts, now, &hide, Part::Cards, then)
    }

    /// Begins a card from an issue or pull request. [`Services::making`] has what to show. Several
    /// views can have a form for the same link, and share what they chose. A title that somebody wrote
    /// is the draft [`card_draft`].
    pub fn open_making(&mut self, accounts: &mut Accounts, url: &str, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.drafts.open(ctx, &card_draft(url));
            match this.making.iter_mut().find(|making| making.url() == url) {
                Some(making) => making.join(ctx),
                None => this.making.push(Making::open(ctx, url)),
            }
        })
    }

    /// A view has closed the form for this link.
    pub fn close_making(&mut self, accounts: &mut Accounts, url: &str, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| {
            let own = this.making.iter().position(|making| making.url() == url);
            if let Some(own) = own
                && this.making[own].is_last()
            {
                this.making.remove(own).close(ctx);
            }
        })
    }

    fn end_making(&mut self, ctx: &mut Ctx<'_>) {
        for making in std::mem::take(&mut self.making) {
            making.close(ctx);
        }
    }

    pub fn choose_board(
        &mut self,
        accounts: &mut Accounts,
        url: &str,
        board: &Id,
        now: Now,
    ) -> Step {
        self.act(accounts, now, |this, ctx| {
            if let Some(making) = this.making.iter_mut().find(|making| making.url() == url) {
                making.choose(ctx, Some(board));
            }
        })
    }

    pub fn choose_column(
        &mut self,
        accounts: &mut Accounts,
        url: &str,
        column: &str,
        now: Now,
    ) -> Step {
        self.act(accounts, now, |this, ctx| {
            if let Some(making) = this.making.iter_mut().find(|making| making.url() == url) {
                making.choose_column(ctx, column);
            }
        })
    }

    /// Makes the card, after the person has read [`Making::question`]. What
    /// [`Services::ended`] says is its ID.
    pub fn make_card(
        &mut self,
        accounts: &mut Accounts,
        url: &str,
        title: &str,
        now: Now,
    ) -> (Option<Id>, Step) {
        let making = self.making(url);
        match making.and_then(|making| making.command(title)) {
            Some(command) => {
                let draft = card_draft(url);
                self.fill_in(accounts, now, &command, Part::GitHub, &draft)
            }
            None => (None, self.nothing(accounts, now)),
        }
    }

    pub fn open_owners(&mut self, accounts: &mut Accounts, again: bool, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.github.open_owners(ctx, look(again));
        })
    }

    pub fn more_owners(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| this.github.more_owners(ctx))
    }

    /// `owner` is the ID of an [`Installation`](aulora_api::github::Installation).
    pub fn open_repositories(
        &mut self,
        accounts: &mut Accounts,
        owner: u64,
        again: bool,
        now: Now,
    ) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.github.open_repositories(ctx, owner, look(again));
        })
    }

    pub fn more_repositories(&mut self, accounts: &mut Accounts, owner: u64, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.github.more_repositories(ctx, owner);
        })
    }

    pub fn open_items(
        &mut self,
        accounts: &mut Accounts,
        shown: &Shown,
        again: bool,
        now: Now,
    ) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.github.open_items(ctx, shown, look(again));
        })
    }

    pub fn more_items(&mut self, accounts: &mut Accounts, shown: &Shown, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.github.more_items(ctx, shown);
        })
    }

    pub fn open_thread(
        &mut self,
        accounts: &mut Accounts,
        subject: &Subject,
        again: bool,
        now: Now,
    ) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.github.open_thread(ctx, subject, look(again));
        })
    }

    /// The next page of comments and reviews.
    pub fn more_talk(&mut self, accounts: &mut Accounts, subject: &Subject, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.github.more_talk(ctx, subject);
        })
    }

    /// The changes of a pull request. They can be large, so only when someone wants them.
    pub fn open_files(&mut self, accounts: &mut Accounts, subject: &Subject, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.github.open_files(ctx, subject);
        })
    }

    pub fn more_files(&mut self, accounts: &mut Accounts, subject: &Subject, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.github.more_files(ctx, subject);
        })
    }

    /// The name of the GitHub account that is connected now. Show it where somebody writes a comment.
    pub fn commenter(&self) -> Option<&str> {
        let account = self.links.active(Service::Github)?.account.as_ref()?;
        Some(account.name.as_str())
    }

    /// The same name, if somebody has begun the comment there with another account. Then ask before it
    /// goes out, and call [`Services::comment_as`] after a yes.
    pub fn other_commenter(&self, subject: &Subject) -> Option<&str> {
        let account = self.links.active(Service::Github)?.account.as_ref()?;
        let begun = self.authors.of(&comment_draft(subject))?;
        (begun != account.id).then_some(account.name.as_str())
    }

    /// Notes with which account a comment is begun.
    fn sign(&mut self, ctx: &mut Ctx<'_>, draft: &str) {
        let is_written = self.drafts.get(draft).is_some_and(|text| !text.is_empty());
        let account = self.links.active(Service::Github);
        let account = account.and_then(|one| one.account.as_ref());
        if draft.starts_with(COMMENT)
            && is_written
            && let Some(account) = account
        {
            self.authors.begun(ctx, draft, &account.id);
        }
        self.sweep_authors(ctx);
    }

    /// The next comment there is a new one. Words that are only on their way can still come back.
    fn sweep_authors(&mut self, ctx: &mut Ctx<'_>) {
        let drafts = &self.drafts;
        self.authors.retain(ctx, |draft| {
            drafts.get(draft) != Some("") || drafts.is_sending(draft)
        });
    }

    /// Sends what is written in the draft [`comment_draft`] of this subject, and clears it.
    /// [`Services::letters`] has the comment until GitHub does. Nothing leaves if it was begun with
    /// another GitHub account, see [`Services::other_commenter`].
    pub fn comment(&mut self, accounts: &mut Accounts, subject: &Subject, now: Now) -> Step {
        self.send_comment(accounts, subject, None, now)
    }

    /// The same with the GitHub account that is connected now, whoever began it. `name` is the one
    /// that the person has read: if it is another one by now, nothing leaves.
    pub fn comment_as(
        &mut self,
        accounts: &mut Accounts,
        subject: &Subject,
        name: &str,
        now: Now,
    ) -> Step {
        self.send_comment(accounts, subject, Some(name), now)
    }

    fn send_comment(
        &mut self,
        accounts: &mut Accounts,
        subject: &Subject,
        agreed: Option<&str>,
        now: Now,
    ) -> Step {
        self.act(accounts, now, |this, ctx| {
            let name = comment_draft(subject);
            let body = match this.drafts.get(&name).and_then(check) {
                None => return,
                Some(Err(words)) => return ctx.tell(words),
                Some(Ok(body)) => body.to_owned(),
            };
            let account = this.links.active(Service::Github);
            let Some(account) = account.and_then(|one| one.account.as_ref()) else {
                return ctx.tell(NO_GITHUB);
            };
            let begun = this.authors.of(&name);
            let is_own = begun.is_none_or(|begun| begun == account.id);
            if agreed.map_or(!is_own, |agreed| agreed != account.name) {
                return ctx.tell(OTHER_GITHUB);
            }
            let wish = Wish::Comment {
                account: account.id.clone(),
                repository: subject.repository.clone(),
                number: subject.number,
                body,
            };
            this.send(ctx, wish, &name);
        })
    }

    /// The outbox takes the words out of the draft in one step, so that no crash and no full
    /// outbox can lose them. One at a time leaves a draft: the next words stay there until then.
    fn send(&mut self, ctx: &mut Ctx<'_>, wish: Wish, draft: &str) {
        let words = match self.drafts.send(ctx, draft) {
            Release::Busy => return ctx.tell(BUSY),
            Release::Nothing => None,
            Release::Words(slot, text) => Some((slot, text)),
        };
        let slot = words.as_ref().map(|(slot, _)| slot.clone());
        let op = self.letters.post(ctx, wish, words);
        if op.is_none() {
            ctx.tell(NO_ID);
        }
        if let Some(slot) = slot {
            self.drafts.left(ctx, &slot, op);
        }
    }

    /// Asks the device once more what it couldn't say, and for what it couldn't store.
    fn read_again(&mut self, ctx: &mut Ctx<'_>) {
        self.reread = None;
        if self.over.is_some() || self.acts.iter().any(|act| act.waits.is_some()) {
            self.drafts.retry(ctx, MEETING);
            self.drafts.retry(ctx, &leaving_draft(MEETING));
        }
        for slot in std::mem::take(&mut self.unread) {
            ctx.step.jobs.push(match slot.as_str() {
                LETTERS => Job::letters(),
                _ => Job::read(slot),
            });
        }
    }

    /// The store can be a moment behind the connection. Without one there is nothing to wait for.
    fn later(&mut self, ctx: &Ctx<'_>) {
        if self.online && self.reread.is_none() {
            self.reread = Some(ctx.server + (500 << self.tries.min(9)));
            self.tries += 1;
        }
    }

    // The calendar.

    /// Someone looks at this range, which is that of
    /// [`View::range`](aulora_client_connections::calendar::View::range).
    pub fn open_calendar(&mut self, accounts: &mut Accounts, range: (i64, i64), now: Now) -> Step {
        self.act(accounts, now, |this, ctx| this.agenda.open(ctx, range))
    }

    /// The person wants the server to ask Google now.
    pub fn sync_calendar(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        self.simple(accounts, now, &Refresh {}, Part::Calendar, Then::Nothing)
    }

    /// Whether the events of a calendar are shown.
    pub fn select_calendar(
        &mut self,
        accounts: &mut Accounts,
        calendar: Id,
        selected: bool,
        now: Now,
    ) -> Step {
        let command = Select { calendar, selected };
        self.simple(accounts, now, &command, Part::Calendar, Then::Calendar)
    }

    /// How many minutes before an event to remind of it, on this device.
    pub fn set_reminder(
        &mut self,
        accounts: &mut Accounts,
        minutes: Option<u16>,
        now: Now,
    ) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.agenda.set_reminder(ctx, minutes);
        })
    }

    /// Sends a change of an event, and forgets the draft that it was written in, if it has a
    /// name.
    /// [`Services::letters`] has it until Google does.
    pub fn change_event(
        &mut self,
        accounts: &mut Accounts,
        wish: Wish,
        draft: &str,
        now: Now,
    ) -> Step {
        self.act(accounts, now, |this, ctx| this.send(ctx, wish, draft))
    }

    // Meetings. Their forms stay open until the server has answered.

    /// Plans what is in the draft for a meeting. That goes once the server has it. The ID is for
    /// [`Services::ended`]. Nothing if this device can't send it.
    ///
    /// The device writes it down before it leaves. If there is no clear answer, also because the
    /// app ends, the same one goes again: with the next connection, or with the next call of this.
    /// What was typed since then is a change of that meeting, and stays in the draft. If it is for
    /// another place by then, it stays the draft of a new one.
    pub fn plan(
        &mut self,
        accounts: &mut Accounts,
        meeting: &CreateMeeting,
        now: Now,
    ) -> (Option<Id>, Step) {
        let mut sent = None;
        let step = self.act(accounts, now, |this, ctx| {
            // One that is there already is no answer to somebody who plans the next.
            let over = this.over.take();
            let last = this.leaving(MEETING);
            let last = last.filter(|last| over.as_ref() != Some(&last.once.op));
            let leaving = last.or_else(|| {
                let text = this.drafts.get(MEETING).unwrap_or_default().to_owned();
                let once = ctx.accounts.once(ctx.number, meeting, ctx.now)?;
                Some(Leaving { once, text })
            });
            let Some(leaving) = leaving else { return };
            sent = Some(leaving.once.op.clone());
            // Another window can have sent it.
            if !this.acts.iter().any(|act| act.op == leaving.once.op) {
                this.write_once(ctx, MEETING, leaving, Then::Form);
            }
        });
        (sent, step)
    }

    /// Saves what is in that draft for a meeting that is there. The ID is the same as for
    /// [`Services::plan`].
    pub fn replan(
        &mut self,
        accounts: &mut Accounts,
        meeting: &UpdateMeeting,
        now: Now,
    ) -> (Option<Id>, Step) {
        self.fill_in(accounts, now, meeting, Part::Meetings, MEETING)
    }

    /// Makes the note of a meeting, or finds the one that somebody has made meanwhile. What
    /// [`Services::ended`] says is its ID. Show
    /// [`NOTE_FOR_ALL`](aulora_client_connections::meeting::NOTE_FOR_ALL) before.
    pub fn note_of_meeting(
        &mut self,
        accounts: &mut Accounts,
        meeting: Id,
        now: Now,
    ) -> (Option<Id>, Step) {
        let command = NoteOfMeeting { meeting };
        self.fill_in(accounts, now, &command, Part::Meetings, "")
    }

    pub fn cancel_meeting(&mut self, accounts: &mut Accounts, meeting: Id, now: Now) -> Step {
        let command = CancelMeeting { meeting };
        self.simple(accounts, now, &command, Part::Meetings, Then::Nothing)
    }

    pub fn lock_meeting(
        &mut self,
        accounts: &mut Accounts,
        meeting: Id,
        locked: bool,
        now: Now,
    ) -> Step {
        let command = LockMeeting { meeting, locked };
        self.simple(accounts, now, &command, Part::Meetings, Then::Nothing)
    }

    /// Puts a meeting into the person's own calendar, or takes it out without a zone. Show
    /// [`COPY_NOTICE`](aulora_api::calendar::COPY_NOTICE) before.
    pub fn copy_meeting(
        &mut self,
        accounts: &mut Accounts,
        meeting: Id,
        zone: Option<String>,
        now: Now,
    ) -> Step {
        let then = match zone {
            Some(_) => Then::Copy,
            None => Then::Nothing,
        };
        let command = CopyMeeting { meeting, zone };
        self.simple(accounts, now, &command, Part::Meetings, then)
    }

    /// Lets someone in who waits, or turns them away.
    pub fn answer_door(
        &mut self,
        accounts: &mut Accounts,
        meeting: Id,
        user: Id,
        welcome: bool,
        now: Now,
    ) -> Step {
        if welcome {
            let command = AdmitWaiting { meeting, user };
            self.simple(accounts, now, &command, Part::Meetings, Then::Nothing)
        } else {
            let command = DeclineWaiting { meeting, user };
            self.simple(accounts, now, &command, Part::Meetings, Then::Nothing)
        }
    }

    /// Lets everyone in who is invited and only too early.
    pub fn admit_early(&mut self, accounts: &mut Accounts, meeting: Id, now: Now) -> Step {
        let command = AdmitEarly { meeting };
        self.simple(accounts, now, &command, Part::Meetings, Then::Nothing)
    }

    /// Waits at the door, or knocks. [`Say::Enter`](crate::Say::Enter) comes when the person
    /// can go in.
    pub fn wait_for(&mut self, accounts: &mut Accounts, meeting: &Id, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| this.meetings.wait(ctx, meeting))
    }

    pub fn stop_waiting(&mut self, accounts: &mut Accounts, meeting: &Id, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| this.meetings.stop(ctx, meeting))
    }

    /// Someone looks at this meeting, for example after a link. If no list here has it, it is
    /// asked for by itself. `again` is for another try after a failure.
    pub fn open_meeting(
        &mut self,
        accounts: &mut Accounts,
        meeting: &Id,
        again: bool,
        now: Now,
    ) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.meetings.open_one(ctx, meeting, again)
        })
    }

    /// Reads the meetings that are over, or with `more` those before the ones that are here.
    pub fn open_past(&mut self, accounts: &mut Accounts, more: bool, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.meetings.open_past(ctx, more)
        })
    }

    /// What came of a change that has a form, once. Nothing as long as the server hasn't said.
    pub fn ended(&mut self, op: &Id) -> Option<Result<Value, Failure>> {
        let at = self.ended.iter().position(|(own, _)| own == op)?;
        Some(self.ended.remove(at).1)
    }

    pub(crate) fn fill_in<C: Command>(
        &mut self,
        accounts: &mut Accounts,
        now: Now,
        command: &C,
        part: Part,
        draft: &str,
    ) -> (Option<Id>, Step) {
        let mut sent = None;
        let step = self.act(accounts, now, |this, ctx| {
            // Without an ID, the form itself says that nothing was sent.
            sent = ctx.change(command);
            this.acts.extend(sent.clone().map(|op| Act {
                op,
                part,
                then: Then::Form,
                draft: this.drafts.get(draft).map(|text| Written {
                    name: draft.to_owned(),
                    text: text.to_owned(),
                    is_new: false,
                    stays: false,
                }),
                waits: None,
            }));
            ctx.changed(part);
        });
        (sent, step)
    }

    pub(crate) fn simple<C: Command>(
        &mut self,
        accounts: &mut Accounts,
        now: Now,
        command: &C,
        part: Part,
        then: Then,
    ) -> Step {
        self.act(accounts, now, |this, ctx| {
            match ctx.change(command) {
                Some(op) => this.acts.push(Act {
                    op,
                    part,
                    then,
                    draft: None,
                    waits: None,
                }),
                None => ctx.tell(NO_ID),
            }
            ctx.changed(part);
        })
    }

    // Drafts. Forms are JSON, for example of
    // [`event::Form`](aulora_client_connections::event::Form).

    /// Reads a draft, if that hasn't happened yet.
    pub fn open_draft(&mut self, accounts: &mut Accounts, name: &str, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| {
            if name == MEETING {
                this.drafts.open(ctx, &leaving_draft(name));
            }
            this.drafts.open(ctx, name);
        })
    }

    /// Nothing until the device has said what it has, and whether that is on its way already.
    pub fn draft(&self, name: &str) -> Option<&str> {
        let is_read = !self.drafts.is_unread(&leaving_draft(name));
        self.drafts.get(name).filter(|_| is_read)
    }

    /// Whether the device can't read what somebody has typed there before. Until it can, nothing
    /// changes that draft. Say [`UNREADABLE`](crate::UNREADABLE), and offer
    /// [`Services::start_without_draft`].
    pub fn is_draft_unknown(&self, name: &str) -> bool {
        self.drafts.is_unknown(name) || self.drafts.is_unknown(&leaving_draft(name))
    }

    /// The view can't read the form in this draft, such as one from a newer version of the app. Then
    /// it is unknown, too.
    pub fn odd_draft(&mut self, accounts: &mut Accounts, name: &str, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| this.drafts.odd(ctx, name))
    }

    /// Somebody has read that, and goes on without what may be there.
    pub fn start_without_draft(&mut self, accounts: &mut Accounts, name: &str, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.drafts.start_without(ctx, &leaving_draft(name));
            this.drafts.start_without(ctx, name);
        })
    }

    /// Whether something is written in any draft of this account, also in one that nobody has
    /// opened since the start, or whether GitHub or Google has refused something that is only on
    /// this device. For the question before someone signs out, which takes them all. Nothing
    /// until the device has said it.
    pub fn has_drafts(&self) -> Option<bool> {
        match (self.drafts.is_any(), self.letters.is_any_refused()) {
            (Some(true), _) | (_, Some(true)) => Some(true),
            (Some(false), Some(false)) => Some(false),
            _ => None,
        }
    }

    /// Stands for all of that. Another number after each change, so that the question can come
    /// again. Nothing if there is nothing. Right after a start only
    /// [`has_unsaved`](crate::has_unsaved) knows.
    pub fn unsaved_mark(&self) -> Option<u64> {
        // Both only go up, so their sum is never the same again.
        let changes = self.drafts.changes() + self.letters.changes();
        (self.has_drafts() == Some(true)).then_some(changes)
    }

    /// The same for what only the memory has: the device hasn't confirmed it, or couldn't take it.
    /// Ask once the device is done with all that it was given.
    pub fn unwritten_mark(&self) -> Option<u64> {
        let all: Vec<_> = self.drafts.unwritten().collect();
        (!all.is_empty()).then(|| {
            let mut mark = DefaultHasher::new();
            all.hash(&mut mark);
            mark.finish()
        })
    }

    /// The words themselves, for copying.
    pub fn unwritten_words(&self) -> Vec<String> {
        self.drafts.unwritten_words()
    }

    /// Whether what was written there is on its way, such as from another window. Then nobody may
    /// send it a second time.
    pub fn is_sending(&self, name: &str) -> bool {
        let mut acts = self.acts.iter().filter_map(|act| act.draft.as_ref());
        self.drafts.is_sending(name) || acts.any(|draft| draft.name == name)
    }

    /// The operation of [`Services::plan`] and the like that has this draft, for a form that didn't
    /// send it itself, such as after a start.
    pub fn sending(&self, name: &str) -> Option<&Id> {
        let of = |act: &&Act| act.draft.as_ref().is_some_and(|draft| draft.name == name);
        self.acts.iter().find(of).map(|act| &act.op)
    }

    /// What was in this draft when that was sent.
    pub fn sent_text(&self, name: &str) -> Option<&str> {
        let mut drafts = self.acts.iter().filter_map(|act| act.draft.as_ref());
        let own = drafts.find(|draft| draft.name == name);
        own.map(|draft| draft.text.as_str())
    }

    /// Whether everything of it is written down.
    pub fn is_draft_saved(&self, name: &str) -> bool {
        self.drafts.is_saved(name)
    }

    /// Empty text forgets it.
    pub fn typed(&mut self, accounts: &mut Accounts, name: &str, text: String, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| {
            // Whoever gives it up doesn't want it sent again. What is on its way still is.
            if text.is_empty() && !this.is_sending(name) && this.leaving(name).is_some() {
                this.drafts.typed(ctx, &leaving_draft(name), String::new());
            }
            this.drafts.typed(ctx, name, text);
            this.sign(ctx, name);
        })
    }
}

fn look(again: bool) -> Look {
    if again { Look::Again } else { Look::Old }
}

/// The name of the draft for a correction in this transcript. There is one at a time.
pub fn correction_draft(transcript: &Id) -> String {
    format!("correction.{transcript}")
}

/// The name of the draft for the answer to an invitation. [`keep`] says what is in it.
///
/// [`keep`]: aulora_client_connections::invite::keep
pub fn reply_draft(key: &Key) -> String {
    format!("reply.{}", key.mark())
}

/// The name of the draft for a comment there.
pub fn comment_draft(subject: &Subject) -> String {
    let repository = subject.repository.to_lowercase();
    format!("{COMMENT}{repository}#{}", subject.number)
}

/// The name of the draft for the title of a card from this link, if somebody wrote another one than
/// GitHub has. It is empty for that one, because nobody has written it.
pub fn card_draft(url: &str) -> String {
    format!("card.{url}")
}
