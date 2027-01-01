//! People without an account who join a call: who waits at its door, and the links that bring
//! them. Nothing of it stays on the device.

use aulora_account::{Accounts, Now, is_unclear};
use aulora_api::{
    Code, Failure, Id,
    guests::{
        AdmitGuest, CreateGuestLink, DenyGuest, GetLobby, GuestLink, GuestLinks, Lobby,
        LobbyChange, RemoveGuest, RevokeGuestLink,
    },
};
use aulora_api_client::Secret;
use aulora_client_calls::invite::{Lobbies, address, code, is_worth_copying};
use serde_json::Value;

use crate::{
    Ctx, Part, Services, Step,
    loaded::{Loaded, parse},
    services::Then,
};

const NO_CHANCE: &str = "This device can’t make a safe link right now. Try again.";
/// How long a code stands for the same wish. Less than [`Accounts::change`] remembers it.
const SAME: u64 = 30 * 60 * 1000;
/// How long a question rests that a busy server left open.
const AGAIN: i64 = 5_000;

/// What a link leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hosted {
    Meeting(Id),
    /// The call of a channel, while there is one.
    Channel {
        channel: Id,
        call: Id,
    },
}

/// What someone wants of a new link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewLink {
    pub hosted: Hosted,
    /// Only for members.
    pub label: String,
    /// From [`lifetimes`](aulora_client_calls::invite::lifetimes).
    pub life_ms: i64,
    pub max_uses: i32,
}

/// A link that the server knows, and that nobody has put away yet.
struct Made {
    hosted: Hosted,
    address: Secret,
    /// What the server said about it.
    link: Option<GuestLink>,
}

#[derive(Default)]
pub struct Guests {
    lobbies: Lobbies,
    /// Questions about the lobby of a call.
    looks: Vec<(u64, Id)>,
    /// Calls of which the server has said whether this person answers for their guests.
    known: Vec<Id>,
    /// Calls whose question got no answer, and when to ask again.
    unanswered: Vec<Id>,
    again_at: Option<i64>,
    links: Option<(Hosted, Loaded<Vec<GuestLink>>)>,
    /// The link that is on its way to the server.
    making: Option<(Id, Hosted, Secret)>,
    /// The code of the last one, for what, and when, until the server has said whether it's there.
    /// Whoever tries again gets the same link, and the server makes no second one.
    code: Option<(NewLink, Secret, u64)>,
    made: Option<Made>,
    problem: Option<String>,
}

impl Guests {
    /// Who waits and who is in, for each call that this person answers for.
    pub fn lobbies(&self) -> &Lobbies {
        &self.lobbies
    }

    /// The links of this meeting or call, after [`Services::open_guests`].
    pub fn links(&self, hosted: &Hosted) -> Option<&Loaded<Vec<GuestLink>>> {
        let (own, links) = self.links.as_ref()?;
        (own == hosted).then_some(links)
    }

    pub fn is_making(&self) -> bool {
        self.making.is_some()
    }

    /// The new link. Only this device ever knew it, so show it until the person puts it away.
    pub fn made(&self, hosted: &Hosted) -> Option<&Secret> {
        let made = self.made.as_ref()?;
        (made.hosted == *hosted).then_some(&made.address)
    }

    /// Why the last link wasn't made.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Asks once who waits there. Afterwards the stream says it.
    pub(crate) fn look(&mut self, ctx: &mut Ctx<'_>, call: &Id) {
        let asks = self.looks.iter().any(|(_, own)| own == call);
        if asks || self.known.contains(call) {
            return;
        }
        if let Some(ticket) = ctx.ask(&GetLobby { call: call.clone() }) {
            self.looks.push((ticket, call.clone()));
        }
    }

    /// Only for calls that go on. Those that this person hosts are asked about at once.
    pub(crate) fn follow(&mut self, ctx: &mut Ctx<'_>, calls: &[Id]) {
        for call in calls {
            self.look(ctx, call);
        }
    }

    /// After a break, anything can be different.
    pub(crate) fn again(&mut self, ctx: &mut Ctx<'_>) {
        let looks = self.looks.drain(..);
        self.unanswered.extend(looks.map(|(_, call)| call));
        self.look_again(ctx);
        for call in std::mem::take(&mut self.known) {
            self.look(ctx, &call);
        }
        let shown = self.links.as_ref().map(|(hosted, _)| hosted.clone());
        if let Some(hosted) = shown {
            self.open(ctx, &hosted);
        }
    }

    fn look_again(&mut self, ctx: &mut Ctx<'_>) {
        self.again_at = None;
        for call in std::mem::take(&mut self.unanswered) {
            self.look(ctx, &call);
        }
    }

    /// The server has revoked this link, or had done so before. Its list says that only later.
    pub(crate) fn revoked(&mut self, ctx: &mut Ctx<'_>, link: &Id) {
        let is_it = |made: &mut Made| made.link.as_ref().is_some_and(|own| own.id == *link);
        self.made.take_if(is_it);
        self.again(ctx);
    }

    /// Nobody copies a link any more that lets nobody in.
    fn drop_dead(&mut self, now: i64) {
        let links = self.links.as_ref().and_then(|(_, links)| links.get());
        let links = links.map_or(&[][..], Vec::as_slice);
        self.made.take_if(|made| {
            let link = made.link.as_ref();
            link.is_some_and(|link| !is_worth_copying(link, links, now))
        });
    }

    /// Only with a connection. The next one asks by itself.
    pub(crate) fn tick(&mut self, ctx: &mut Ctx<'_>) {
        self.drop_dead(ctx.server);
        if self.again_at.is_some_and(|at| at <= ctx.server) {
            self.look_again(ctx);
        }
    }

    /// One event of the stream of meetings. False if it isn't about guests.
    pub(crate) fn hear(&mut self, ctx: &mut Ctx<'_>, kind: &str, data: &Value) -> bool {
        if kind != "lobby" {
            return false;
        }
        if let Ok(LobbyChange { call, lobby }) = serde_json::from_value(data.clone()) {
            match lobby {
                Some(_) => self.set(call, lobby),
                None => self.lose(ctx, call),
            }
            ctx.changed(Part::Guests);
        }
        true
    }

    /// Its guests aren't this person's business now. They can be again, such as from inside the
    /// call, so it counts as a call that nobody has asked about.
    fn lose(&mut self, ctx: &mut Ctx<'_>, call: Id) {
        self.known.retain(|known| *known != call);
        self.unanswered.retain(|own| *own != call);
        let asked = self.looks.len();
        self.looks.retain(|(_, own)| *own != call);
        // The answer that is on its way can be older than this.
        if self.looks.len() < asked {
            self.look(ctx, &call);
        }
        self.lobbies.set(call, None);
    }

    fn set(&mut self, call: Id, lobby: Option<Lobby>) {
        if !self.known.contains(&call) {
            self.known.push(call.clone());
        }
        self.lobbies.set(call, lobby);
    }

    /// The person may no longer see any of it.
    pub(crate) fn close(&mut self, ctx: &mut Ctx<'_>) {
        *self = Self::default();
        ctx.changed(Part::Guests);
    }

    pub(crate) fn open(&mut self, ctx: &mut Ctx<'_>, hosted: &Hosted) {
        let (call, meeting) = match hosted {
            Hosted::Meeting(id) => (None, Some(id.clone())),
            Hosted::Channel { call, .. } => (Some(call.clone()), None),
        };
        if self.links(hosted).is_none() {
            self.links = Some((hosted.clone(), Loaded::default()));
            self.problem = None;
        }
        let ticket = ctx.ask(&GuestLinks { call, meeting });
        if let Some((_, links)) = &mut self.links {
            links.asks(ticket);
        }
        ctx.changed(Part::Guests);
    }

    fn make(&mut self, ctx: &mut Ctx<'_>, new: NewLink) {
        if self.making.is_some() {
            return;
        }
        (self.made, self.problem) = (None, None);
        ctx.changed(Part::Guests);
        let origin = ctx.accounts.account(ctx.number);
        let origin = origin.map(|one| one.kept.origin.as_str().to_owned());
        let now = ctx.now.ticks;
        let before = self
            .code
            .take_if(|(own, _, at)| *own == new && now.saturating_sub(*at) < SAME);
        let made = before.or_else(|| {
            let random = ctx.accounts.random()?;
            let mut first = [0; 32];
            first.copy_from_slice(&random[..32]);
            Some((new.clone(), Secret::new(code(first)), now))
        });
        let Some((origin, made)) = origin.zip(made) else {
            self.problem = Some(NO_CHANCE.into());
            return;
        };
        let code = made.1.expose().to_owned();
        let link = Secret::new(address(&origin, &code));
        self.code = Some(made);
        let (channel, meeting) = match &new.hosted {
            Hosted::Meeting(id) => (None, Some(id.clone())),
            Hosted::Channel { channel, .. } => (Some(channel.clone()), None),
        };
        let label = new.label.trim();
        let sent = ctx.change(&CreateGuestLink {
            code,
            channel,
            meeting,
            label: (!label.is_empty()).then(|| label.to_owned()),
            life_ms: Some(new.life_ms),
            max_uses: Some(new.max_uses),
        });
        match sent {
            Some(op) => self.making = Some((op, new.hosted, link)),
            None => self.problem = Some(NO_CHANCE.into()),
        }
    }

    pub(crate) fn knows(&self, op: &Id) -> bool {
        self.making.as_ref().is_some_and(|(own, ..)| own == op)
    }

    /// Whether it was the new link.
    pub(crate) fn done(
        &mut self,
        ctx: &mut Ctx<'_>,
        op: &Id,
        result: Result<&Value, &Failure>,
    ) -> bool {
        let Some((_, hosted, address)) = self.making.take_if(|(own, ..)| own == op) else {
            return false;
        };
        if !result.is_err_and(is_unclear) {
            self.code = None;
        }
        match result {
            Ok(output) => {
                // Whoever makes a link answers for its guests from then on.
                if let Hosted::Channel { call, .. } = &hosted {
                    self.known.retain(|known| known != call);
                    self.look(ctx, call);
                }
                if self.links(&hosted).is_some() {
                    self.open(ctx, &hosted);
                }
                let link = serde_json::from_value(output.clone()).ok();
                self.made = Some(Made {
                    hosted,
                    address,
                    link,
                });
            }
            Err(failure) => self.problem = Some(failure.message.clone()),
        }
        ctx.changed(Part::Guests);
        true
    }

    pub(crate) fn answered(
        &mut self,
        ctx: &mut Ctx<'_>,
        ticket: u64,
        answer: &Result<String, Failure>,
    ) -> bool {
        if let Some((_, links)) = &mut self.links
            && links.answered(ticket, answer, ctx.server)
        {
            self.drop_dead(ctx.server);
            ctx.changed(Part::Guests);
            return true;
        }
        let Some(at) = self.looks.iter().position(|(own, _)| *own == ticket) else {
            return false;
        };
        let (_, call) = self.looks.remove(at);
        // An event that came meanwhile has all of it, and is newer.
        if self.known.contains(&call) {
            return true;
        }
        match parse::<Option<Lobby>>(answer) {
            Ok(lobby) => {
                self.set(call, lobby);
                ctx.changed(Part::Guests);
            }
            // The stream says only what changes, so somebody who waits already would go unseen.
            Err(failure) if matches!(failure.code, Code::Unavailable | Code::RateLimited) => {
                let after = failure.retry_after_ms.and_then(|ms| i64::try_from(ms).ok());
                let at = ctx.server + after.unwrap_or(0).max(AGAIN);
                self.again_at = Some(self.again_at.map_or(at, |set| set.min(at)));
                self.unanswered.push(call);
            }
            Err(_) => {}
        }
        true
    }

    pub(crate) fn wake(&self, server: i64, online: bool) -> Option<i64> {
        let again = self.again_at.filter(|_| online);
        let made = self.made.as_ref().and_then(|made| made.link.as_ref());
        let ends = made.map(|link| link.expires_at).filter(|at| *at > server);
        let wakes = self.lobbies.wake(server).into_iter();
        wakes.chain(again).chain(ends).min()
    }
}

impl Services {
    pub fn guests(&self) -> &Guests {
        &self.guests
    }

    /// Reads the links of a meeting or a call.
    pub fn open_guests(&mut self, accounts: &mut Accounts, hosted: &Hosted, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| this.guests.open(ctx, hosted))
    }

    /// Asks who waits at a call. Meetings that the person hosts are asked about by themselves,
    /// so this is for the call of a channel that they are in.
    pub fn open_lobby(&mut self, accounts: &mut Accounts, call: &Id, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| this.guests.look(ctx, call))
    }

    /// Makes a link. [`Guests::made`] has it once the server knows about it.
    pub fn make_link(&mut self, accounts: &mut Accounts, new: NewLink, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| this.guests.make(ctx, new))
    }

    /// The person has copied the link, or doesn't need it.
    pub fn put_link_away(&mut self, accounts: &mut Accounts, now: Now) -> Step {
        self.act(accounts, now, |this, ctx| {
            this.guests.made = None;
            ctx.changed(Part::Guests);
        })
    }

    /// Guests who are in already stay.
    pub fn revoke_link(&mut self, accounts: &mut Accounts, link: Id, now: Now) -> Step {
        let command = RevokeGuestLink { link: link.clone() };
        let then = Then::Revoked(link);
        self.simple(accounts, now, &command, Part::Guests, then)
    }

    /// Lets a guest in who waits, or turns them away.
    pub fn answer_guest(
        &mut self,
        accounts: &mut Accounts,
        guest: Id,
        welcome: bool,
        now: Now,
    ) -> Step {
        if welcome {
            let command = AdmitGuest { guest };
            self.simple(accounts, now, &command, Part::Guests, Then::Nothing)
        } else {
            let command = DenyGuest { guest };
            self.simple(accounts, now, &command, Part::Guests, Then::Nothing)
        }
    }

    /// Puts a guest out. Their browser can't use the same link again.
    pub fn remove_guest(&mut self, accounts: &mut Accounts, guest: Id, now: Now) -> Step {
        let command = RemoveGuest { guest };
        self.simple(accounts, now, &command, Part::Guests, Then::Nothing)
    }
}
