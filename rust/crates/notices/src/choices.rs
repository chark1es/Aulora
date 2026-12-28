//! What someone chose on the server, for all of their devices: for the workspace, for each
//! channel and conversation, and for Do Not Disturb. `aulora_api::notifications` has the
//! rules, so the server decides about wakes in the same way.

use std::collections::{BTreeMap, BTreeSet};

use aulora_api::{
    Id,
    notifications::{Dnd, Effective, Level, Mute, Preference, Preferences, Reason},
    people::Choice,
};

use crate::Roster;

/// What a choice is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Scope {
    Workspace,
    /// A channel or a conversation.
    Channel(Id),
    /// Every channel that is in it now, one by one. A channel that comes later follows the
    /// workspace. Say so next to the choice.
    Category(Id),
}

/// A change by the person. `None` follows the workspace, and in the workspace what is usual.
#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    Level(Scope, Option<Level>),
    Mute(Scope, Option<Mute>),
    /// Whether `@everyone` and `@here` are left out.
    NoBroadcasts(Scope, Option<bool>),
    Dnd(Dnd),
    /// Whether reviews on GitHub are left out.
    NoReviews(bool),
    /// Whether lost connections are left out.
    NoConnections(bool),
    /// The same choice as in the menu of the profile. Do Not Disturb is one of them.
    Status(Choice),
}

/// One change for the server.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum One {
    Level(Option<Id>, Option<Level>),
    Mute(Option<Id>, Option<Mute>),
    NoBroadcasts(Option<Id>, Option<bool>),
    Dnd(Dnd),
    NoReviews(bool),
    NoConnections(bool),
    Status(Choice),
}

impl One {
    fn place(&self) -> Option<&Option<Id>> {
        match self {
            Self::Level(place, _) | Self::Mute(place, _) | Self::NoBroadcasts(place, _) => {
                Some(place)
            }
            Self::Dnd(_) | Self::NoReviews(_) | Self::NoConnections(_) | Self::Status(_) => None,
        }
    }
}

/// What all channels of a category have, or that they differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Same<T> {
    Yes(T),
    Mixed,
}

/// What happens beside the choice to hear everything of a place. Nobody hears of a channel's
/// messages without being in it, so the server joins it with that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Joins {
    /// They are in it already, or there is nothing to join.
    Nothing,
    Channel,
    /// Those of a category that they aren't in yet.
    Channels,
    /// They can't join now, and the server refuses the choice. Don't offer it.
    Refused,
}

impl Joins {
    fn of(lists: &dyn Roster, scope: &Scope, now: i64) -> Self {
        let mut places = places(lists, scope).into_iter().flatten();
        if !places.any(|channel| is_outside(lists, &channel)) {
            return Self::Nothing;
        }
        let timeout = lists.me().and_then(|me| me.timeout_until);
        match scope {
            _ if timeout.is_some_and(|until| until > now) => Self::Refused,
            Scope::Category(_) => Self::Channels,
            _ => Self::Channel,
        }
    }

    /// Say this beside the choice, before anyone makes it.
    pub fn words(self) -> Option<&'static str> {
        Some(match self {
            Self::Nothing => return None,
            Self::Channel => "All messages: You join this channel with it.",
            Self::Channels => "All messages: You join its channels with it.",
            Self::Refused => "All messages: You have to join for that, and in a timeout you can’t.",
        })
    }
}

/// Whether they see this channel and aren't in it.
fn is_outside(lists: &dyn Roster, channel: &Id) -> bool {
    let own = lists.channel(channel);
    own.is_some_and(|own| !own.joined && !own.kind.is_direct())
}

/// One row of the settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chosen {
    pub level: Same<Option<Level>>,
    pub mute: Same<Option<Mute>>,
    pub no_broadcasts: Same<Option<bool>>,
    /// What comes of it together with the workspace.
    pub effective: Same<Effective>,
    /// What else happens with everything of it.
    pub joins: Joins,
    /// The server hasn't confirmed all of it yet. While offline this can take long.
    pub saving: bool,
}

/// What applies.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Held {
    workspace: Preference,
    channels: BTreeMap<Id, Preference>,
    dnd: Dnd,
    no_reviews: bool,
    no_connections: bool,
}

impl Held {
    pub fn effective(&self, channel: Option<&Id>, now: i64) -> Effective {
        let place = channel.and_then(|channel| self.channels.get(channel));
        Effective::of(&self.workspace, place, now)
    }
}

/// The choices of one account.
#[derive(Clone, Debug, Default)]
pub struct Choices {
    /// What the server has.
    held: Option<Held>,
    status: Option<Choice>,
    /// Pages that are here already.
    pages: Option<Held>,
    /// On their way, in order.
    edits: Vec<(Id, One)>,
}

impl Choices {
    /// Whether anything can be decided yet.
    pub fn is_known(&self) -> bool {
        self.held.is_some() && self.status.is_some()
    }

    /// Returns where the next page begins.
    pub(crate) fn page(&mut self, first: bool, page: Preferences) -> Option<Id> {
        if first {
            self.pages = None;
        }
        let pages = self.pages.get_or_insert_default();
        pages.workspace = page.workspace;
        pages.dnd = page.dnd;
        pages.no_reviews = page.no_reviews;
        pages.no_connections = page.no_connections;
        let channels = page.channels.into_iter();
        pages
            .channels
            .extend(channels.map(|one| (one.channel, one.preference)));
        if page.next.is_none() {
            self.held = self.pages.take();
        }
        page.next
    }

    pub(crate) fn set_status(&mut self, choice: Choice) {
        self.status = Some(choice);
    }

    pub(crate) fn sent(&mut self, op: Id, edit: One) {
        self.edits.push((op, edit));
    }

    /// The server took it, or refused it. Nothing if it wasn't one of these.
    pub(crate) fn settled(&mut self, op: &Id, taken: bool) -> Option<One> {
        let at = self.edits.iter().position(|(own, _)| own == op)?;
        let (_, edit) = self.edits.remove(at);
        if taken {
            if let One::Status(choice) = edit {
                self.status = Some(choice);
            } else if let Some(held) = &mut self.held {
                apply(held, &edit);
            }
        }
        Some(edit)
    }

    /// What applies now, with everything that is on its way.
    pub(crate) fn current(&self) -> Held {
        let mut held = self.held.clone().unwrap_or_default();
        for (_, edit) in &self.edits {
            apply(&mut held, edit);
        }
        held
    }

    /// The channels and conversations that are muted now, each by itself. Nothing in it follows
    /// from the workspace.
    pub fn muted(&self, now: i64) -> BTreeSet<Id> {
        let channels = self.current().channels.into_iter();
        let muted = channels.filter(|(_, own)| own.mute.is_some_and(|mute| mute.applies(now)));
        muted.map(|(channel, _)| channel).collect()
    }

    /// What the person chose as their status.
    pub fn status(&self) -> Option<Choice> {
        let edits = self.edits.iter().rev();
        let mut status = edits.filter_map(|(_, edit)| match edit {
            One::Status(choice) => Some(*choice),
            _ => None,
        });
        status.next().or(self.status)
    }

    /// What Do Not Disturb silences.
    pub fn dnd(&self) -> Dnd {
        self.current().dnd
    }

    pub fn no_reviews(&self) -> bool {
        self.current().no_reviews
    }

    pub fn no_connections(&self) -> bool {
        self.current().no_connections
    }

    /// Whether a change without a place is on its way.
    pub fn is_saving(&self) -> bool {
        self.edits.iter().any(|(_, edit)| edit.place().is_none())
    }

    /// Whether any change is on its way. It is lost if the app ends now.
    pub fn is_busy(&self) -> bool {
        !self.edits.is_empty()
    }

    /// What applies in a channel, or without one in the workspace.
    pub fn effective(&self, channel: Option<&Id>, now: i64) -> Effective {
        self.current().effective(channel, now)
    }

    /// The channels that someone chose to hear everything of, each by itself.
    pub(crate) fn whole(&self) -> Vec<Id> {
        let all = self.current().channels.into_iter();
        all.filter(|(_, own)| own.level == Some(Level::All))
            .map(|(channel, _)| channel)
            .collect()
    }

    /// Whether Do Not Disturb keeps this silent.
    pub(crate) fn disturbs(&self, reason: Reason) -> bool {
        self.status() == Some(Choice::Dnd) && self.dnd().silences(reason)
    }

    /// When the first mute ends.
    pub(crate) fn next_change(&self, now: i64) -> Option<i64> {
        let held = self.current();
        let all = held.channels.values().chain([&held.workspace]);
        all.filter_map(|one| match one.mute {
            Some(Mute::Until(at)) if at > now => Some(at),
            _ => None,
        })
        .min()
    }

    /// What is chosen for a scope. Nothing until the server said it, and for a category
    /// without channels.
    pub fn of(&self, lists: &dyn Roster, scope: &Scope, now: i64) -> Option<Chosen> {
        self.held.as_ref()?;
        let held = self.current();
        let places = places(lists, scope);
        let mut chosen: Option<Chosen> = None;
        for place in &places {
            let own = match place {
                Some(channel) => held.channels.get(channel).copied().unwrap_or_default(),
                None => held.workspace,
            };
            let own_place = place.as_ref().map(|_| &own);
            let effective = Effective::of(&held.workspace, own_place, now);
            let saving = self.edits.iter().any(|(_, one)| one.place() == Some(place));
            match &mut chosen {
                None => {
                    chosen = Some(Chosen {
                        level: Same::Yes(own.level),
                        mute: Same::Yes(own.mute),
                        no_broadcasts: Same::Yes(own.no_broadcasts),
                        effective: Same::Yes(effective),
                        joins: Joins::of(lists, scope, now),
                        saving,
                    });
                }
                Some(chosen) => {
                    chosen.level.meet(own.level);
                    chosen.mute.meet(own.mute);
                    chosen.no_broadcasts.meet(own.no_broadcasts);
                    chosen.effective.meet(effective);
                    chosen.saving |= saving;
                }
            }
        }
        chosen
    }
}

impl<T: PartialEq> Same<T> {
    fn meet(&mut self, other: T) {
        if *self != Self::Yes(other) {
            *self = Self::Mixed;
        }
    }
}

fn apply(held: &mut Held, edit: &One) {
    let preference = match edit.place() {
        Some(Some(channel)) => held.channels.entry(channel.clone()).or_default(),
        _ => &mut held.workspace,
    };
    match edit {
        One::Level(_, level) => preference.level = *level,
        One::Mute(_, mute) => preference.mute = *mute,
        One::NoBroadcasts(_, no) => preference.no_broadcasts = *no,
        One::Dnd(dnd) => held.dnd = *dnd,
        One::NoReviews(no) => held.no_reviews = *no,
        One::NoConnections(no) => held.no_connections = *no,
        One::Status(_) => {}
    }
}

/// The places of a scope. `None` is the workspace.
fn places(lists: &dyn Roster, scope: &Scope) -> Vec<Option<Id>> {
    match scope {
        Scope::Workspace => vec![None],
        Scope::Channel(channel) => vec![Some(channel.clone())],
        Scope::Category(category) => {
            let all = lists.channels();
            all.filter(|channel| channel.category.as_ref() == Some(category))
                .filter(|channel| !channel.archived)
                .map(|channel| Some(channel.id.clone()))
                .collect()
        }
    }
}

/// The changes that an edit needs. Places that have it already are left out, unless they still
/// have to be joined for it.
pub(crate) fn split(choices: &Choices, lists: &dyn Roster, edit: &Edit) -> Vec<One> {
    let held = choices.current();
    let own = |place: &Option<Id>| match place {
        Some(channel) => held.channels.get(channel).copied().unwrap_or_default(),
        None => held.workspace,
    };
    match edit {
        Edit::Level(scope, level) => places(lists, scope)
            .into_iter()
            .filter(|place| {
                let outside = |channel: &Id| is_outside(lists, channel);
                own(place).level != *level
                    || *level == Some(Level::All) && place.as_ref().is_some_and(outside)
            })
            .map(|place| One::Level(place, *level))
            .collect(),
        Edit::Mute(scope, mute) => places(lists, scope)
            .into_iter()
            .filter(|place| own(place).mute != *mute)
            .map(|place| One::Mute(place, *mute))
            .collect(),
        Edit::NoBroadcasts(scope, no) => places(lists, scope)
            .into_iter()
            .filter(|place| own(place).no_broadcasts != *no)
            .map(|place| One::NoBroadcasts(place, *no))
            .collect(),
        Edit::Dnd(dnd) => vec![One::Dnd(*dnd)],
        Edit::NoReviews(no) => vec![One::NoReviews(*no)],
        Edit::NoConnections(no) => vec![One::NoConnections(*no)],
        Edit::Status(choice) => vec![One::Status(*choice)],
    }
}
