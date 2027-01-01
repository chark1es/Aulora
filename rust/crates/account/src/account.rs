//! Someone who is signed in to one server: the live connection, and what it brings.

use std::collections::VecDeque;

use aulora_api::{
    Code, Command, Failure, Id, Query, Server, SessionOver,
    access::{Channels, Directs, GetJoining, Joining, Preferences},
    bots::BotNames,
    chat::{MAX_CHANNELS, ReadMark, Unread, UnreadCounts},
    identity::{self, GetMe, Sessions},
    people::PeopleById,
    webhooks::WebhookNames,
};
use aulora_api_client::{
    Connection, Effect, Link, News, Origin, Reader, Secret,
    sign_in::{Method, Session},
};
use aulora_client_chat::{
    authors::Kind,
    unread::{Total, Turns, total},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    Ask, Asked, Do, Gone, Lapse, Refusal, Tickets, Timer,
    counts::{self, Counts},
    lists::{Lists, Need, PEOPLE, Standing, WORKSPACE},
};

/// How long to wait before a question that the server couldn't answer is asked again.
const AGAIN: u64 = 5_000;

/// What stays on the device when the app ends. It is sealed before it is written.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    pub origin: Origin,
    pub user: Id,
    pub session: Id,
    pub token: Secret,
    /// Someone deletes the account, and the server hasn't said how that went. It is written
    /// down, so that the app still knows after a restart.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deleting: bool,
    /// The session is over, and somebody has to sign in again. The token stays, to ask whether
    /// the account is gone for good meanwhile. The server takes it for nothing else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lapsed: Option<Lapsed>,
}

/// An account that waits for its person to sign in again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lapsed {
    pub why: Lapse,
    /// What it was called, since nobody can ask any more.
    pub name: String,
}

impl Kept {
    /// Whether both are the same sign-in, also if one of them is marked as `deleting`.
    pub fn is_same(&self, other: &Self) -> bool {
        self.origin == other.origin
            && self.user == other.user
            && self.session == other.session
            && self.token == other.token
    }
}

pub(crate) enum Work {
    /// Ends this session, which is another device's.
    End(Id),
    Join,
}

/// Why an account shows nothing, or nothing new.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Connected, and not in the workspace.
    Outside,
    /// Connected, and its lists are on their way.
    Loading,
    Connecting,
    /// It tries again by itself.
    Offline,
    /// Trying again won't help until someone does something about it.
    Refused(Refusal),
    SignedOut,
    /// Somebody signs out here. It goes once this device can't sign them in again.
    Leaving,
}

impl Status {
    pub fn message(self) -> &'static str {
        match self {
            Self::Outside => "This account isn’t in the workspace yet.",
            Self::Loading => "Loading…",
            Self::Connecting => "Connecting…",
            Self::Offline => "Offline. Trying again by itself.",
            Self::Refused(refusal) => refusal.message(),
            Self::SignedOut => "Signed out.",
            Self::Leaving => "Signing out…",
        }
    }
}

pub struct Account {
    /// Names it for as long as the app runs.
    pub number: u64,
    pub kept: Kept,
    pub lists: Lists,
    counts: Counts,
    /// Whether counts are asked for: a window is shown, or the app hears everything without
    /// one.
    awake: bool,
    /// The devices that are signed in to this account, once someone looks at them.
    pub sessions: Option<Vec<identity::Session>>,
    /// What this account changes now, under its operation. One thing at a time.
    work: Option<(Id, Work)>,
    /// How it can get into the workspace, while it is outside.
    pub joining: Option<Joining>,
    /// Why the last question or change failed.
    pub problem: Option<String>,
    /// The server ended this session.
    pub(crate) over: bool,
    /// Why, if the server said it with what ended it.
    pub(crate) reason: Option<SessionOver>,
    /// The operation that deletes the account, until it has an answer.
    deletion: Option<Id>,
    /// Nobody knows how that went, and the session goes on. So somebody has to ask.
    unclear: bool,
    /// That question is on its way. What comes before its answer can be from before the
    /// deletion, and proves nothing.
    asking: bool,
    /// The server has deleted the account.
    deleted: bool,
    /// Somebody signs out of it here, and whether the next start knows that already.
    pub(crate) parting: Option<bool>,
    live: Connection,
    /// The one socket that counts.
    socket: Option<u64>,
    refused: Option<Refusal>,
    /// Keeps the account's own stream open.
    _own: Option<Reader>,
    /// The last event of it that was heard, or that a snapshot knew of.
    own_at: Option<i64>,
    /// Those of the workspace and of names.
    shared: Vec<Reader>,
    /// Questions to ask again.
    again: Vec<Need>,
    /// When that is, and when the counts are asked for again.
    again_at: Due,
    count_at: Due,
    /// What the connection said, for the app.
    pub(crate) news: Vec<News>,
}

/// When a timer ends. The one that runs is replaced by the next of its name, so only an earlier one
/// may be set. Otherwise whoever sets it again all the time puts it off for ever.
#[derive(Default)]
struct Due(Option<u64>);

impl Due {
    fn wake(&mut self, timer: Timer, after: u64, now: u64) -> Option<Do> {
        let at = now.saturating_add(after);
        if self.0.is_some_and(|set| set <= at) {
            return None;
        }
        self.0 = Some(at);
        Some(Do::Wake { timer, after })
    }
}

impl Account {
    pub(crate) fn new(number: u64, kept: Kept, random: fn() -> f64) -> Self {
        let mut live = Connection::native(random);
        if kept.lapsed.is_some() {
            // Nothing is sent or kept for later until someone signs in again. There is nobody
            // yet to whom it could say anything.
            let _ = live.sign_out();
        }
        Self {
            number,
            lists: Lists::new(kept.user.clone()),
            counts: Counts::default(),
            awake: true,
            kept,
            sessions: None,
            work: None,
            joining: None,
            problem: None,
            over: false,
            reason: None,
            deletion: None,
            unclear: false,
            asking: false,
            deleted: false,
            parting: None,
            live,
            socket: None,
            refused: None,
            _own: None,
            own_at: None,
            shared: vec![],
            again: vec![],
            again_at: Due::default(),
            count_at: Due::default(),
            news: vec![],
        }
    }

    /// The server's address without its scheme, which is `https` or this device.
    pub fn host(&self) -> &str {
        let origin = self.kept.origin.as_str();
        origin.split_once("://").map_or(origin, |(_, host)| host)
    }

    pub fn name(&self) -> &str {
        let before = self.kept.lapsed.as_ref().map(|it| it.name.as_str());
        self.lists.name().or(before).unwrap_or(self.host())
    }

    /// Why somebody has to sign in again. Nothing while there is a session. Without one an
    /// account shows nothing but its name: its lists are empty, and nothing can be asked or
    /// changed.
    pub fn lapse(&self) -> Option<Lapse> {
        self.kept.lapsed.as_ref().map(|it| it.why)
    }

    /// Somebody has just signed out of it here, with [`Accounts::leave`](crate::Accounts::leave).
    /// Show that, and let nobody write anything there any more.
    pub fn is_leaving(&self) -> bool {
        self.parting.is_some()
    }

    /// Whether anything may be sent and taken for it. Not once somebody has said that they leave,
    /// however long this device takes to forget them.
    pub(crate) fn is_active(&self) -> bool {
        self.lapse().is_none() && !self.is_leaving()
    }

    /// Every channel that can be searched, with the time of its last message. The busiest
    /// come first.
    pub fn readable(&self) -> Vec<(Id, Option<i64>)> {
        let last = |id: &Id| self.unread(id).and_then(|one| one.last_at);
        let all = self.lists.readable();
        let mut all: Vec<_> = all.map(|one| (one.id.clone(), last(&one.id))).collect();
        all.sort_by_key(|(_, last)| std::cmp::Reverse(*last));
        all
    }

    /// How much this person hasn't read in a channel. Nothing until it is known, and where
    /// they may not read.
    pub fn unread(&self, channel: &Id) -> Option<&Unread> {
        self.counts.of(channel)
    }

    /// The same for the whole workspace. What someone hid doesn't count.
    pub fn waiting(&self) -> Total {
        let shown = |one: &&Unread| !self.lists.is_hidden(&one.channel);
        total(self.counts.all().filter(shown))
    }

    pub fn is_ending(&self, session: &Id) -> bool {
        matches!(&self.work, Some((_, Work::End(ending))) if ending == session)
    }

    pub fn is_joining(&self) -> bool {
        matches!(self.work, Some((_, Work::Join)))
    }

    /// Sends one change. The answer comes on the live connection.
    pub(crate) fn change<C: Command>(
        &mut self,
        op: Id,
        work: Work,
        command: &C,
        now: u64,
        tickets: &mut Tickets,
    ) -> Vec<Do> {
        self.problem = None;
        self.work = Some((op.clone(), work));
        let args = serde_json::to_value(command).unwrap_or_default();
        self.act(now, tickets, |live, now| {
            live.command(op, C::NAME, args, now)
        })
    }

    fn own_stream(&self) -> String {
        format!("user:{}", self.kept.user)
    }

    pub fn is_online(&self) -> bool {
        self.live.link() == Link::Online
    }

    /// Under which new operations are made. Nothing without a connection. A part of an app that
    /// begins later has missed [`News::Welcome`](aulora_api_client::News::Welcome), and finds
    /// it here.
    pub fn epoch(&self) -> Option<i64> {
        self.live.epoch()
    }

    /// Nothing while all is well.
    pub fn status(&self) -> Option<Status> {
        if self.is_leaving() {
            return Some(Status::Leaving);
        }
        if self.kept.lapsed.is_some() {
            return Some(Status::SignedOut);
        }
        match (self.live.link(), self.refused) {
            (Link::Online, _) => match self.lists.standing() {
                Standing::Outside => Some(Status::Outside),
                Standing::Unknown => Some(Status::Loading),
                Standing::Member => None,
            },
            (_, Some(refusal)) => Some(Status::Refused(refusal)),
            (Link::Connecting, None) => Some(Status::Connecting),
            (Link::Offline, None) => Some(Status::Offline),
            (Link::SignedOut | Link::Suspended, None) => Some(Status::SignedOut),
        }
    }

    /// The connection that is open or on its way.
    #[cfg(feature = "device")]
    pub(crate) fn socket(&self) -> Option<u64> {
        self.socket
    }

    pub(crate) fn has_socket(&self, socket: u64) -> bool {
        self.socket == Some(socket)
    }

    pub(crate) fn start(&mut self, now: u64, tickets: &mut Tickets) -> Vec<Do> {
        self.live.belongs_to(self.kept.user.clone());
        let stream = self.own_stream();
        let (own, mut effects) = self.live.subscribe(&stream, None);
        self._own = Some(own);
        effects.extend(self.live.signed_in(now));
        self.carry_out(effects, now, tickets)
    }

    /// Lets the connection decide, and does what it says.
    pub(crate) fn act(
        &mut self,
        now: u64,
        tickets: &mut Tickets,
        decide: impl FnOnce(&mut Connection, u64) -> Vec<Effect>,
    ) -> Vec<Do> {
        let effects = decide(&mut self.live, now);
        self.carry_out(effects, now, tickets)
    }

    pub(crate) fn received(&mut self, frame: Server, now: u64, tickets: &mut Tickets) -> Vec<Do> {
        if let Server::SignInRequired { reason } = &frame {
            self.reason = *reason;
        }
        self.act(now, tickets, |live, now| live.received(frame, now))
    }

    /// The socket is gone, or never opened.
    pub(crate) fn closed(
        &mut self,
        refused: Option<Refusal>,
        now: u64,
        tickets: &mut Tickets,
    ) -> Vec<Do> {
        self.socket = None;
        self.refused = refused;
        self.act(now, tickets, Connection::closed)
    }

    /// The server refused to open the live connection for this session.
    pub(crate) fn refused(
        &mut self,
        reason: Option<SessionOver>,
        now: u64,
        tickets: &mut Tickets,
    ) -> Vec<Do> {
        self.reason = reason;
        self.act(now, tickets, |live, _| live.refused())
    }

    /// Asks whether a session that is over still has the same reason. The account can have
    /// been deleted since, or have lost its place, and then nothing of it may stay here.
    pub(crate) fn ask_why(&self, tickets: &mut Tickets) -> Do {
        self.send(query(&GetMe {}), Asked::StillOver(self.number), tickets)
    }

    /// The server doesn't know the token any more.
    pub(crate) fn unauthorized(&mut self, now: u64, tickets: &mut Tickets) -> Vec<Do> {
        // The token is the account's for good, so this is always about its session.
        self.act(now, tickets, |live, _| live.expired(live.session()))
    }

    /// No window is shown. The account's own stream goes on, and so do its calls, for an app that
    /// follows them: they ring, and one can be running. With `hears` everything else does too.
    /// Nobody is at this device either way, which the server has to know: it decides about
    /// presence, and about whether the person's phone rings.
    pub(crate) fn background(&mut self, hears: bool, now: u64, tickets: &mut Tickets) -> Vec<Do> {
        self.awake = hears;
        if hears {
            return self.act(now, tickets, |live, _| live.activity(false));
        }
        let own = self.own_stream();
        self.act(now, tickets, |live, _| {
            let mut effects = live.background(&[own.as_str(), "calls"]);
            effects.extend(live.activity(false));
            effects
        })
    }

    pub(crate) fn foreground(&mut self, now: u64, tickets: &mut Tickets) -> Vec<Do> {
        self.awake = true;
        let mut out = self.act(now, tickets, |live, now| {
            let mut effects = live.foreground(now);
            effects.extend(live.activity(true));
            effects
        });
        out.extend(self.recount(tickets));
        out
    }

    /// Someone removes the account from this device. Nothing is sent or tried again
    /// after this.
    pub(crate) fn leave(&mut self, now: u64, tickets: &mut Tickets) -> Vec<Do> {
        self.act(now, tickets, |live, _| live.sign_out())
    }

    /// The same for one that stays in the list until this device has forgotten the sign-in.
    pub(crate) fn part(&mut self, now: u64, tickets: &mut Tickets) -> Vec<Do> {
        self.parting = Some(false);
        let out = self.leave(now, tickets);
        // Somebody wanted that, so the session isn't over for a reason that has to be told.
        self.over = false;
        // What it still waited for goes with it, and nobody has to hear that it failed.
        self.news.retain(|news| matches!(news, News::Link(_)));
        out
    }

    pub(crate) fn close(&mut self) -> Vec<Do> {
        let socket = self.socket.take();
        socket
            .map(|socket| Do::Close { socket })
            .into_iter()
            .collect()
    }

    fn carry_out(&mut self, effects: Vec<Effect>, now: u64, tickets: &mut Tickets) -> Vec<Do> {
        let mut out = vec![];
        let mut effects = VecDeque::from(effects);
        while let Some(effect) = effects.pop_front() {
            match effect {
                Effect::Open => {
                    out.extend(self.close());
                    let socket = tickets.next();
                    self.socket = Some(socket);
                    out.push(Do::Open {
                        socket,
                        origin: self.kept.origin.clone(),
                        token: self.kept.token.clone(),
                    });
                }
                Effect::Close => out.extend(self.close()),
                Effect::Send(frame) => {
                    if let (Some(socket), Ok(text)) = (self.socket, serde_json::to_string(&frame)) {
                        out.push(Do::Frame { socket, text });
                    }
                }
                // Only for pages.
                Effect::Probe(_) => {}
                Effect::Wake(after) => out.push(Do::Wake {
                    timer: Timer::Live(self.number),
                    after,
                }),
                Effect::Tell(news) => {
                    let gone = self.count(&news, now, tickets, &mut out);
                    let changes_lists = self.changes_lists(&news);
                    let has_missed = self.has_missed(&news);
                    let mut needs = self.hear(news);
                    if has_missed {
                        needs.extend(self.lists.renew());
                        self.count_all(now, &mut out);
                    }
                    for need in needs {
                        effects.extend(self.provide(need, now, tickets, &mut out));
                    }
                    if let Some(reader) = gone {
                        effects.extend(self.live.unsubscribe(reader, now));
                    }
                    if changes_lists {
                        effects.extend(self.count_channels(now, tickets, &mut out));
                    }
                }
            }
        }
        out
    }

    /// Whether the channels can be others after this.
    fn changes_lists(&self, news: &News) -> bool {
        match news {
            News::Snapshot { stream, .. }
            | News::Event { stream, .. }
            | News::Closed { stream, .. } => self.is_for_lists(stream),
            _ => false,
        }
    }

    /// Takes what is about unread messages. Returns the stream that ended, if one did.
    fn count(
        &mut self,
        news: &News,
        now: u64,
        tickets: &mut Tickets,
        out: &mut Vec<Do>,
    ) -> Option<Reader> {
        match news {
            News::Link(Link::Online) => out.extend(self.recount(tickets)),
            News::Snapshot { stream, data, .. }
            | News::Event {
                stream,
                data: Some(data),
                ..
            } if counts::channel(stream).is_some() => {
                if let Ok(one) = Unread::deserialize(data) {
                    self.counts.take(one, Turns::EVENT);
                }
            }
            News::Closed { stream, error }
                if matches!(error.code, Code::Denied | Code::NotFound) =>
            {
                return self.counts.closed(&counts::channel(stream)?);
            }
            // A mark on another device changes the counts without an event for them. These
            // two are only told to the account itself.
            News::Event {
                stream,
                kind,
                data: Some(data),
                ..
            } if *stream == self.own_stream() => match kind.as_str() {
                "read" => {
                    let mark = ReadMark::deserialize(data).ok();
                    if let Some(mark) = mark.filter(|mark| self.counts.covers(&mark.id)) {
                        out.extend(self.ask_counts(vec![mark.id], tickets));
                    }
                }
                "threads" => self.count_all(now, out),
                _ => {}
            },
            _ => {}
        }
        None
    }

    /// Whether this says that events of the person's own stream were missed. After a long time
    /// without a connection a snapshot takes their place. One that another view asked for has
    /// nothing new.
    fn has_missed(&mut self, news: &News) -> bool {
        let own = self.own_stream();
        match news {
            News::Snapshot { stream, head, .. } if *stream == own => {
                self.own_at.replace(*head).is_some_and(|at| at != *head)
            }
            News::Event { stream, seq, .. } if *stream == own => {
                self.own_at = self.own_at.max(Some(*seq));
                false
            }
            _ => false,
        }
    }

    /// Asks for all channels once, and soon. Also for those with a stream of their own: that says
    /// nothing of what was read elsewhere.
    fn count_all(&mut self, now: u64, out: &mut Vec<Do>) {
        if !self.counts.stale {
            self.counts.stale = true;
            out.extend(self.wake_counts(counts::SOON, now));
        }
    }

    fn wake_counts(&mut self, after: u64, now: u64) -> Option<Do> {
        self.count_at.wake(Timer::Counts(self.number), after, now)
    }

    /// The timer for the counts has ended.
    pub(crate) fn count_again(&mut self, tickets: &mut Tickets) -> Vec<Do> {
        self.count_at = Due::default();
        self.recount(tickets)
    }

    /// Counts for the channels that this person has now.
    fn count_channels(
        &mut self,
        now: u64,
        tickets: &mut Tickets,
        out: &mut Vec<Do>,
    ) -> Vec<Effect> {
        let (new, gone) = self.counts.set(self.lists.counted());
        out.extend(self.ask_counts(new, tickets));
        let gone = gone.into_iter();
        gone.flat_map(|reader| self.live.unsubscribe(reader, now))
            .collect()
    }

    fn ask_counts(&mut self, channels: Vec<Id>, tickets: &mut Tickets) -> Vec<Do> {
        let turn = self.counts.asking(&channels);
        let some = channels.chunks(MAX_CHANNELS);
        some.filter_map(|some| self.ask(Need::Counts(some.to_vec(), turn), tickets))
            .collect()
    }

    /// Asks for the counts that no stream brings. Not while nobody looks: the next window
    /// does it.
    fn recount(&mut self, tickets: &mut Tickets) -> Vec<Do> {
        if !self.awake || !self.is_online() {
            return vec![];
        }
        let due = self.counts.due();
        self.ask_counts(due, tickets)
    }

    /// Follows a stream, or asks a question.
    fn provide(
        &mut self,
        need: Need,
        now: u64,
        tickets: &mut Tickets,
        out: &mut Vec<Do>,
    ) -> Vec<Effect> {
        match need {
            Need::Follow(true) => {
                let mut effects = vec![];
                // The names go first, so that no change falls between them and the lists.
                for stream in [PEOPLE, WORKSPACE] {
                    let (reader, more) = self.live.subscribe(stream, None);
                    self.shared.push(reader);
                    effects.extend(more);
                }
                effects
            }
            Need::Follow(false) => {
                let mut effects = vec![];
                for reader in std::mem::take(&mut self.shared) {
                    effects.extend(self.live.unsubscribe(reader, now));
                }
                effects
            }
            question => {
                out.extend(self.ask(question, tickets));
                vec![]
            }
        }
    }

    fn ask(&self, need: Need, tickets: &mut Tickets) -> Option<Do> {
        let ask = match &need {
            Need::Channels(_, after) => query(&Channels {
                after: after.clone(),
            }),
            Need::Directs(_, before) => query(&Directs {
                before: before.clone(),
            }),
            Need::Preferences(_, after) => query(&Preferences {
                after: after.clone(),
            }),
            Need::Names(users) => query(&PeopleById {
                users: users.clone(),
            }),
            Need::Authors(Kind::Bot, users) => query(&BotNames {
                users: users.clone(),
            }),
            Need::Authors(Kind::Webhook, users) => query(&WebhookNames {
                users: users.clone(),
            }),
            Need::Joining => query(&GetJoining {}),
            Need::Counts(channels, _) => query(&UnreadCounts {
                channels: channels.clone(),
            }),
            Need::Follow(_) => return None,
        };
        Some(self.send(ask, Asked::Need(self.number, need), tickets))
    }

    pub(crate) fn ask_names(&mut self, people: Vec<Id>, tickets: &mut Tickets) -> Vec<Do> {
        let needs = self.lists.ask_all(people);
        let asks = needs.into_iter().filter_map(|need| self.ask(need, tickets));
        asks.collect()
    }

    pub(crate) fn ask_sessions(&mut self, tickets: &mut Tickets) -> Do {
        self.problem = None;
        self.send(query(&Sessions {}), Asked::Sessions(self.number), tickets)
    }

    /// A request that carries this account's token.
    pub(crate) fn send(&self, ask: Ask, asked: Asked, tickets: &mut Tickets) -> Do {
        Do::Send {
            ticket: tickets.ask(asked),
            origin: self.kept.origin.clone(),
            token: Some(self.kept.token.clone()),
            ask,
        }
    }

    /// The answer to what [`Lists`] needed.
    pub(crate) fn answered(
        &mut self,
        need: Need,
        answer: Result<String, Failure>,
        now: u64,
        tickets: &mut Tickets,
    ) -> Vec<Do> {
        let text = match answer {
            Ok(text) => text,
            Err(failure) if failure.code == Code::SignInRequired => {
                return self.unauthorized(now, tickets);
            }
            Err(failure) if matches!(failure.code, Code::Unavailable | Code::RateLimited) => {
                self.again.push(need);
                let after = failure.retry_after_ms.unwrap_or(0).max(AGAIN);
                let wake = self.again_at.wake(Timer::Again(self.number), after, now);
                return wake.into_iter().collect();
            }
            // Such as after losing the workspace meanwhile. The stream says so too.
            Err(_) => {
                match need {
                    Need::Counts(wanted, _) => self.counts.unanswered(&wanted),
                    Need::Authors(kind, _) => {
                        self.lists.answered_authors(kind, None);
                    }
                    _ => {}
                }
                return vec![];
            }
        };
        if let Need::Counts(wanted, turn) = &need {
            let found = read(&text).unwrap_or_default();
            return self.counted((wanted.as_slice(), *turn), found, now, tickets);
        }
        let needs = match need {
            Need::Channels(round, _) => {
                read(&text).map(|page| self.lists.more_channels(round, page))
            }
            Need::Directs(round, _) => read(&text).map(|page| self.lists.more_directs(round, page)),
            Need::Preferences(round, _) => {
                read(&text).map(|page| self.lists.more_preferences(round, page))
            }
            Need::Names(wanted) => read(&text).map(|people| self.lists.found(&wanted, people)),
            Need::Authors(kind, _) => Some(self.lists.answered_authors(kind, read(&text))),
            Need::Joining => {
                self.joining = read(&text);
                None
            }
            Need::Follow(_) | Need::Counts(..) => None,
        };
        let mut out = vec![];
        for need in needs.unwrap_or_default() {
            let effects = self.provide(need, now, tickets, &mut out);
            out.extend(self.carry_out(effects, now, tickets));
        }
        let effects = self.count_channels(now, tickets, &mut out);
        out.extend(self.carry_out(effects, now, tickets));
        out
    }

    /// Follows each channel from its count on.
    fn counted(
        &mut self,
        (wanted, turn): (&[Id], u64),
        found: Vec<Unread>,
        now: u64,
        tickets: &mut Tickets,
    ) -> Vec<Do> {
        let lists = &self.lists;
        let is_own = |id: &Id| {
            let channel = lists.channel(id);
            channel.is_some_and(|channel| channel.joined || channel.kind.is_direct())
        };
        let (follow, gone) = self.counts.answered(wanted, turn, found, is_own);
        let mut effects = vec![];
        for reader in gone {
            effects.extend(self.live.end(reader));
        }
        for (channel, cursor) in follow {
            let stream = counts::stream(&channel);
            let (reader, more) = self.live.subscribe(&stream, Some(cursor));
            self.counts.follows(channel, reader);
            effects.extend(more);
        }
        let mut out = self.carry_out(effects, now, tickets);
        if self.counts.has_rest() {
            out.extend(self.wake_counts(counts::ASK_AGAIN, now));
        }
        out
    }

    /// Asks what couldn't be answered before.
    pub(crate) fn retry(&mut self, tickets: &mut Tickets) -> Vec<Do> {
        self.again_at = Due::default();
        let again = std::mem::take(&mut self.again);
        again
            .into_iter()
            .filter_map(|need| self.ask(need, tickets))
            .collect()
    }

    pub(crate) fn follow(
        &mut self,
        stream: &str,
        from: Option<i64>,
        now: u64,
        tickets: &mut Tickets,
    ) -> (Reader, Vec<Do>) {
        let (reader, effects) = self.live.subscribe(stream, from);
        (reader, self.carry_out(effects, now, tickets))
    }

    /// The server's time in Unix milliseconds. Nothing before it said it.
    pub fn server_time(&self, now: u64) -> Option<i64> {
        self.live.server_time(now)
    }

    fn works_on(&self, op: &Id) -> bool {
        self.work.as_ref().is_some_and(|(own, _)| own == op)
    }

    /// An app can follow others, which use the same words for something else.
    fn is_for_lists(&self, stream: &str) -> bool {
        stream == WORKSPACE || stream == PEOPLE || stream == self.own_stream()
    }

    /// The next operation deletes the account.
    pub(crate) fn deletes(&mut self, op: Id) {
        self.deletion = Some(op);
        self.kept.deleting = true;
    }

    /// What becomes of it, once it is [`Self::over`]: it is gone from this device, or it stays
    /// for whoever signs in again. Only a server that says so takes a draft away.
    pub(crate) fn fate(&self) -> Result<Lapse, Gone> {
        match self.reason {
            _ if self.deleted => Err(Gone::Deleted),
            // Such a session was over before it could delete anything.
            Some(SessionOver::PasswordChanged) => Ok(Lapse::PasswordChanged),
            Some(SessionOver::RanOut) => Ok(Lapse::RanOut),
            _ if self.kept.deleting => Err(Gone::PerhapsDeleted),
            Some(SessionOver::Ended) => Err(Gone::ByServer),
            None => Ok(Lapse::Unknown),
        }
    }

    /// What to keep of it for the next sign-in.
    pub(crate) fn lapsed(&self, why: Lapse) -> Kept {
        Kept {
            deleting: false,
            lapsed: Some(Lapsed {
                why,
                name: self.name().to_owned(),
            }),
            ..self.kept.clone()
        }
    }

    /// Follows what becomes of a deletion.
    fn hear_of_deletion(&mut self, news: &News) {
        let own = |op: &Id| self.deletion.as_ref() == Some(op);
        match news {
            News::Done { op, .. } if own(op) => {
                self.deleted = true;
                self.over = true;
            }
            News::Failed { op, error } if own(op) => {
                self.deletion = None;
                // These say that nobody knows. Everything else is a refusal, also the question
                // for a password, after which it is another operation.
                self.kept.deleting = matches!(
                    error.code,
                    Code::SignInRequired | Code::Unavailable | Code::Expired
                );
                self.unclear = self.kept.deleting && error.code != Code::SignInRequired;
            }
            // The server says such things only to a session that is good. An answer to a request
            // isn't enough, since that can have been on its way before.
            News::Welcome { .. }
            | News::Done { .. }
            | News::Snapshot { .. }
            | News::Event { .. }
            | News::Ready { .. } => self.is_there(),
            _ => {}
        }
    }

    /// The server has just taken this session. Without an operation on its way, nothing is
    /// deleted any more.
    pub(crate) fn is_there(&mut self) {
        if self.deletion.is_none() && !self.asking {
            self.kept.deleting = false;
        }
    }

    /// Asks whether the account is still there, if nobody knows. Something else can say so too,
    /// but that can be hours later, and the session could end before for another reason.
    pub(crate) fn clear_up(&mut self, tickets: &mut Tickets) -> Option<Do> {
        let asks = std::mem::take(&mut self.unclear) && !self.over;
        self.asking |= asks;
        asks.then(|| self.send(query(&GetMe {}), Asked::StillThere(self.number), tickets))
    }

    /// That question has an answer, or will never have one.
    pub(crate) fn has_asked(&mut self) {
        self.asking = false;
    }

    /// Everything but the answers to this account's own work goes to the app too.
    fn hear(&mut self, news: News) -> Vec<Need> {
        self.hear_of_deletion(&news);
        let own =
            matches!(&news, News::Done { op, .. } | News::Failed { op, .. } if self.works_on(op));
        let needs = self.take(&news);
        if !own {
            self.news.push(news);
        }
        needs
    }

    fn take(&mut self, news: &News) -> Vec<Need> {
        match news {
            News::Link(link) => {
                match link {
                    Link::Online => self.refused = None,
                    // The second can't happen with a token of one's own. If it does,
                    // nothing here belongs to whoever the server means.
                    Link::SignedOut | Link::Suspended => self.over = true,
                    Link::Offline | Link::Connecting => {}
                }
                vec![]
            }
            News::Snapshot { stream, data, .. } if self.is_for_lists(stream) => {
                self.lists.snapshot(stream, data)
            }
            News::Event {
                stream,
                kind,
                data: Some(data),
                ..
            } if self.is_for_lists(stream) => self.lists.event(kind, data),
            News::Done { op, .. } if self.works_on(op) => {
                // After joining, the lists come by themselves.
                if let Some((_, Work::End(gone))) = self.work.take()
                    && let Some(sessions) = &mut self.sessions
                {
                    sessions.retain(|session| session.id != gone);
                }
                vec![]
            }
            News::Failed { op, error } if self.works_on(op) => {
                self.work = None;
                self.problem = Some(error.message.clone());
                vec![]
            }
            News::Closed { stream, error }
                if stream == WORKSPACE && matches!(error.code, Code::Denied | Code::NotFound) =>
            {
                self.lists.lost()
            }
            _ => vec![],
        }
    }
}

fn read<T: DeserializeOwned>(text: &str) -> Option<T> {
    serde_json::from_str(text).ok()
}

pub(crate) fn query<Q: Query>(query: &Q) -> Ask {
    asking(Q::NAME, serde_json::to_string(query).ok())
}

pub(crate) fn query_by_name(name: &str, args: &serde_json::Value) -> Ask {
    asking(name, Some(args.to_string()))
}

fn asking(name: &str, body: Option<String>) -> Ask {
    Ask {
        method: Method::Post,
        path: format!("{}/{name}", aulora_api::QUERY),
        body: body.map(Secret::new),
    }
}

impl From<Session> for Kept {
    fn from(session: Session) -> Self {
        Self {
            origin: session.origin,
            user: session.user,
            session: session.id,
            // `SignIn` never finishes without one in an app.
            token: session.token.unwrap_or_else(|| Secret::new("")),
            deleting: false,
            lapsed: None,
        }
    }
}
