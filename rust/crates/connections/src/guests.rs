//! People without an account who join a call: who waits at its door, and the links that bring
//! them. Nothing of it stays on the device.

use aulora_account::{Accounts, Now};
use aulora_api::{
    Failure, Id,
    guests::{
        AdmitGuest, CreateGuestLink, DenyGuest, GetLobby, GuestLink, GuestLinks, Lobby,
        LobbyChange, RemoveGuest, RevokeGuestLink,
    },
};
use aulora_api_client::Secret;
use aulora_client_calls::invite::{Lobbies, address, code};
use serde_json::Value;

use crate::{
    Ctx, Part, Services, Step,
    loaded::{Loaded, parse},
    services::Then,
};

const NO_CHANCE: &str = "This device can’t make a safe link right now. Try again.";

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

/// A question about the lobby of a call.
struct Look {
    ticket: u64,
    call: Id,
    /// How much was known then. An event that came meanwhile is newer than the answer.
    news: u32,
}

#[derive(Default)]
pub struct Guests {
    lobbies: Lobbies,
    looks: Vec<Look>,
    /// Calls of which the server has said whether this person answers for their guests.
    known: Vec<Id>,
    news: u32,
    links: Option<(Hosted, Loaded<Vec<GuestLink>>)>,
    /// The link that is on its way to the server.
    making: Option<(Id, Hosted, Secret)>,
    made: Option<(Hosted, Secret)>,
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
        let (own, link) = self.made.as_ref()?;
        (own == hosted).then_some(link)
    }

    /// Why the last link wasn't made.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    /// Asks once who waits there. Afterwards the stream says it.
    pub(crate) fn look(&mut self, ctx: &mut Ctx<'_>, call: &Id) {
        let asks = self.looks.iter().any(|look| look.call == *call);
        if asks || self.known.contains(call) {
            return;
        }
        if let Some(ticket) = ctx.ask(&GetLobby { call: call.clone() }) {
            self.looks.push(Look {
                ticket,
                call: call.clone(),
                news: self.news,
            });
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
        self.looks.clear();
        for call in std::mem::take(&mut self.known) {
            self.look(ctx, &call);
        }
        let shown = self.links.as_ref().map(|(hosted, _)| hosted.clone());
        if let Some(hosted) = shown {
            self.open(ctx, &hosted);
        }
    }

    /// One event of the stream of meetings. False if it isn't about guests.
    pub(crate) fn hear(&mut self, ctx: &mut Ctx<'_>, kind: &str, data: &Value) -> bool {
        if kind != "lobby" {
            return false;
        }
        if let Ok(LobbyChange { call, lobby }) = serde_json::from_value(data.clone()) {
            self.news = self.news.wrapping_add(1);
            self.set(call, Some(lobby));
            ctx.changed(Part::Guests);
        }
        true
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
        let Some((origin, random)) = origin.zip(ctx.accounts.random()) else {
            self.problem = Some(NO_CHANCE.into());
            return;
        };
        let mut first = [0; 32];
        first.copy_from_slice(&random[..32]);
        let code = code(first);
        let link = Secret::new(address(&origin, &code));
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
        result: Result<(), &Failure>,
    ) -> bool {
        let Some((_, hosted, link)) = self.making.take_if(|(own, ..)| own == op) else {
            return false;
        };
        match result {
            Ok(()) => {
                // Whoever makes a link answers for its guests from then on.
                if let Hosted::Channel { call, .. } = &hosted {
                    self.known.retain(|known| known != call);
                    self.look(ctx, call);
                }
                if self.links(&hosted).is_some() {
                    self.open(ctx, &hosted);
                }
                self.made = Some((hosted, link));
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
            ctx.changed(Part::Guests);
            return true;
        }
        let Some(at) = self.looks.iter().position(|look| look.ticket == ticket) else {
            return false;
        };
        let Look { call, news, .. } = self.looks.remove(at);
        // A failure says nothing, and the next connection asks again.
        if let Ok(lobby) = parse::<Option<Lobby>>(answer) {
            if self.news == news {
                self.set(call, lobby);
                ctx.changed(Part::Guests);
            } else {
                self.look(ctx, &call);
            }
        }
        true
    }

    pub(crate) fn wake(&self, server: i64) -> Option<i64> {
        self.lobbies.wake(server)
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
        let command = RevokeGuestLink { link };
        self.simple(accounts, now, &command, Part::Guests, Then::Links)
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
