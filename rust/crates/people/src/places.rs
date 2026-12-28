//! What someone does with a channel or a conversation for themselves: start one, come and go,
//! and put it where they want it. Changing the channel itself belongs to `aulora-settings`.

use aulora_account::{Account, Accounts, Now, Standing, read};
use aulora_api::{
    Failure, Id,
    access::{
        BlockUsers, Channel, ChannelKind, HideChannel, JoinChannel, LeaveChannel, OpenDirect,
        Override, Permission, PinDirect, Target,
    },
    chat::{Anchor, History, MarkRead},
};

use crate::{Choosing, People, Say, Step, people::OFFLINE};

/// What is on its way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Doing {
    Start(Vec<Id>),
    Do(Id, Offer),
    Block(Id),
    /// The note about this person, with this text.
    Note(Id, String),
}

/// What a menu offers for a channel or a conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Offer {
    /// Everything in it counts as read.
    Read,
    Pin,
    Unpin,
    Hide,
    Show,
    Join,
    Leave,
}

/// Something to ask before it happens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub title: String,
    pub text: &'static str,
    /// The button that does it.
    pub yes: &'static str,
}

impl Offer {
    pub fn label(self, kind: ChannelKind) -> &'static str {
        match self {
            Self::Read => "Mark as read",
            Self::Pin => "Pin conversation",
            Self::Unpin => "Unpin conversation",
            Self::Hide => "Hide from list",
            Self::Show => "Show in list",
            Self::Join => "Join channel",
            Self::Leave if kind.is_direct() => "Leave group",
            Self::Leave => "Leave channel",
        }
    }

    /// `title` is what this person calls the channel. Nothing if it can simply be undone.
    pub fn question(self, channel: &Channel, title: &str) -> Option<Question> {
        if self != Self::Leave {
            return None;
        }
        let text = if channel.kind.is_direct() {
            "You can’t read it any more, and the others can. It comes back when one of them starts \
             the same group again."
        } else if channel.private {
            "You can’t see this channel any more. Someone who manages it has to let you in again."
        } else {
            return None;
        };
        Some(Question {
            title: format!("Leave {title}?"),
            text,
            yes: "Leave",
        })
    }
}

/// What this person can do with a channel now. `now` is the server's time. The server checks
/// it again.
pub fn offers(account: &Account, channel: &Id, now: i64) -> Vec<Offer> {
    let lists = &account.lists;
    let me = lists.me().filter(|_| lists.standing() == Standing::Member);
    let (Some(me), Some(own)) = (me, lists.channel(channel)) else {
        return vec![];
    };
    let mut offers = vec![];
    if account.unread(channel).is_some_and(|one| one.unread > 0) {
        offers.push(Offer::Read);
    }
    if own.kind.is_direct() {
        let is_pinned = lists.is_pinned(channel);
        offers.push(if is_pinned { Offer::Unpin } else { Offer::Pin });
    }
    if lists.is_hidden(channel) {
        offers.push(Offer::Show);
    } else if !own.archived {
        // One that is archived stands at the end anyway.
        offers.push(Offer::Hide);
    }
    let is_silent = me.timeout_until.is_some_and(|until| until > now);
    match own.kind {
        // The server hides it instead.
        ChannelKind::Dm => {}
        _ if own.joined => offers.push(Offer::Leave),
        ChannelKind::GroupDm => {}
        _ if !is_silent => offers.push(Offer::Join),
        _ => {}
    }
    offers
}

/// The people who can't see a channel, by its overrides.
pub fn blocked(overrides: &[Override]) -> Vec<Id> {
    let denies = |one: &&Override| one.deny.contains(Permission::ViewChannel);
    let people = overrides.iter().filter(denies);
    let people = people.filter_map(|one| match &one.target {
        Target::Member(user) => Some(user.clone()),
        Target::Role(_) => None,
    });
    people.collect()
}

impl People {
    /// Starts the conversation with these people, or opens the one that is there. When it can
    /// be opened, [`Say::Open`] says so.
    pub fn talk_to(&mut self, accounts: &mut Accounts, who: &Choosing, now: Now) -> Step {
        let mut step = Step::default();
        let mut users = who.chosen().to_vec();
        users.sort();
        let doing = Doing::Start(users.clone());
        if self.is_under_way(&doing) {
            return self.finish(accounts, step, now);
        }
        let problem = who.problem();
        let problem = problem.or_else(|| (!self.is_connected(accounts)).then(|| OFFLINE.into()));
        if let Some(text) = problem {
            step.says.push(Say::Tell(text));
            return self.finish(accounts, step, now);
        }
        let group = users.len() > 1;
        self.send(
            accounts,
            &OpenDirect { users, group },
            doing,
            now,
            &mut step,
        );
        self.finish(accounts, step, now)
    }

    /// Whether a new conversation is on its way.
    pub fn is_starting(&self) -> bool {
        self.under_way()
            .any(|doing| matches!(doing, Doing::Start(_)))
            || self.is_opening()
    }

    /// Does what a menu offers. Ask [`Offer::question`] first.
    pub fn act(&mut self, accounts: &mut Accounts, channel: &Id, offer: Offer, now: Now) -> Step {
        let mut step = Step::default();
        let doing = Doing::Do(channel.clone(), offer);
        if self.is_under_way(&doing) {
            return self.finish(accounts, step, now);
        }
        if !self.is_connected(accounts) {
            step.says.push(Say::Tell(OFFLINE.to_owned()));
            return self.finish(accounts, step, now);
        }
        self.command(accounts, channel, offer, now, &mut step);
        self.finish(accounts, step, now)
    }

    pub(crate) fn command(
        &mut self,
        accounts: &mut Accounts,
        channel: &Id,
        offer: Offer,
        now: Now,
        step: &mut Step,
    ) {
        let doing = Doing::Do(channel.clone(), offer);
        let channel = channel.clone();
        match offer {
            Offer::Read => self.read_all(accounts, channel, step),
            Offer::Pin | Offer::Unpin => {
                let pinned = offer == Offer::Pin;
                let command = PinDirect { channel, pinned };
                self.send(accounts, &command, doing, now, step);
            }
            Offer::Hide | Offer::Show => {
                let hidden = offer == Offer::Hide;
                let command = HideChannel { channel, hidden };
                self.send(accounts, &command, doing, now, step);
            }
            Offer::Join => self.send(accounts, &JoinChannel { channel }, doing, now, step),
            Offer::Leave => self.send(accounts, &LeaveChannel { channel }, doing, now, step),
        }
    }

    /// The mark needs the number of the newest message, which only a conversation that is open
    /// has. So this asks for that message first.
    fn read_all(&mut self, accounts: &mut Accounts, channel: Id, step: &mut Step) {
        if self.reading.iter().any(|(_, own)| *own == channel) {
            return;
        }
        let question = History {
            channel: channel.clone(),
            from: Anchor::Newest,
            limit: Some(1),
        };
        if let Some((ticket, dos)) = accounts.ask(self.number, &question) {
            self.reading.push((ticket, channel));
            step.dos.extend(dos);
        }
    }

    /// The newest message is here, if this was the answer about it.
    pub(crate) fn newest(
        &mut self,
        accounts: &mut Accounts,
        ticket: u64,
        answer: &Result<String, Failure>,
        now: Now,
        step: &mut Step,
    ) -> bool {
        let Some(at) = self.reading.iter().position(|(own, _)| *own == ticket) else {
            return false;
        };
        let (_, channel) = self.reading.remove(at);
        let window = match answer {
            Ok(text) => read::<History>(text),
            Err(failure) => {
                step.says.push(Say::Tell(failure.message.clone()));
                return true;
            }
        };
        let newest = window.and_then(|window| Some(window.messages.last()?.seq));
        if let Some(seq) = newest {
            let doing = Doing::Do(channel.clone(), Offer::Read);
            self.send(accounts, &MarkRead { channel, seq }, doing, now, step);
        }
        true
    }

    /// Whether something about this channel is on its way.
    pub fn is_acting(&self, channel: &Id) -> bool {
        let mut all = self.under_way();
        all.any(|doing| match doing {
            Doing::Do(own, _) | Doing::Block(own) => own == channel,
            Doing::Start(_) | Doing::Note(..) => false,
        })
    }

    /// Takes the sight of a channel from someone, or gives it back. `overrides` is what the
    /// server said last about this channel. It keeps everyone else as they are there.
    pub fn block(
        &mut self,
        accounts: &mut Accounts,
        channel: &Id,
        overrides: &[Override],
        user: &Id,
        blocks: bool,
        now: Now,
    ) -> Step {
        let mut step = Step::default();
        let doing = Doing::Block(channel.clone());
        // The whole list goes out, so a second one has to know what became of the first.
        if self.is_under_way(&doing) {
            return self.finish(accounts, step, now);
        }
        if !self.is_connected(accounts) {
            step.says.push(Say::Tell(OFFLINE.to_owned()));
            return self.finish(accounts, step, now);
        }
        let mut users = blocked(overrides);
        users.retain(|other| other != user);
        if blocks {
            users.push(user.clone());
        }
        let channel = channel.clone();
        self.send(
            accounts,
            &BlockUsers { channel, users },
            doing,
            now,
            &mut step,
        );
        self.finish(accounts, step, now)
    }
}
