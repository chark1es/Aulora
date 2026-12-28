//! Changing the order of channels and categories. A move shows at once, and is
//! taken back if the server refuses it.
use crate::Workspace;
use aulora_api::{
    Id,
    access::{ArrangeCategories, Channel, MoveChannel},
};
use aulora_client_chat::order::{Group, Move, apply, place_category, step_category, step_channel};
use aulora_web_identity::act;
use leptos::{prelude::*, task::spawn_local};
use std::time::Duration;

/// What the group without a category is called.
pub const LOOSE: &str = "Channels";
/// The server's own order arrives well within this time after its answer.
const SETTLES: Duration = Duration::from_secs(3);

/// A move that lies over the order that the server has told.
#[derive(Clone, PartialEq)]
pub(crate) struct Pending {
    number: u32,
    sent: bool,
    change: Move,
}

impl Workspace {
    /// Channels by category, those without one first. Without conversations.
    /// Moves that are on their way are in it.
    pub fn arranged(&self) -> Vec<Group> {
        let mut groups = self.known_order();
        self.moves.with(|moves| {
            for pending in moves {
                apply(&mut groups, &pending.change);
            }
        });
        groups
    }

    /// Whether the reader sees a channel in the list, and not under those that
    /// are hidden and archived.
    pub fn is_listed(&self, channel: &Channel) -> bool {
        let preferences = self.preferences();
        let hidden = preferences.with(|own| own.get(&channel.id).is_some_and(|own| own.hidden));
        !channel.archived && !hidden
    }

    /// Moves something, unless it is there already. True if it moved.
    pub fn arrange(&self, change: Move) -> bool {
        let now = untrack(|| self.arranged());
        let mut next = now.clone();
        apply(&mut next, &change);
        if next == now {
            return false;
        }
        let number = self.next_move.with_value(|number| *number);
        self.next_move.set_value(number.wrapping_add(1));
        let sent = false;
        self.moves.update(|moves| {
            moves.push(Pending {
                number,
                sent,
                change: change.clone(),
            });
        });
        if let Move::Channel { channel, .. } = &change {
            untrack(|| self.say_place(&next, channel));
        }
        let sending = self
            .sending_moves
            .try_update_value(|on| std::mem::replace(on, true));
        if sending == Some(false) {
            let workspace = *self;
            spawn_local(async move {
                workspace.send_moves().await;
                workspace.sending_moves.set_value(false);
            });
        }
        true
    }

    /// One after the other, because each counts from the one before.
    async fn send_moves(&self) {
        while let Some(next) = self
            .moves
            .try_update(|moves| {
                let next = moves.iter_mut().find(|own| !own.sent)?;
                next.sent = true;
                Some(next.clone())
            })
            .flatten()
        {
            let shell = self.shell();
            let done = match next.change {
                Move::Channel {
                    channel,
                    category,
                    before,
                } => {
                    let command = MoveChannel {
                        channel,
                        category,
                        before,
                    };
                    act(shell, &command).await
                }
                Move::Categories(categories) => act(shell, &ArrangeCategories { categories }).await,
            };
            let workspace = *self;
            let number = next.number;
            let settle = move || {
                workspace
                    .moves
                    .update(|moves| moves.retain(|own| own.number != number));
            };
            if done.is_some() {
                set_timeout(settle, SETTLES);
            } else {
                settle();
            }
        }
    }

    /// One place up or down, for keys and buttons. Returns where the channel
    /// went, or `None` at either end of the list.
    pub fn step_channel(&self, channel: &Id, down: bool) -> Option<Move> {
        let change =
            untrack(|| step_channel(&self.arranged(), channel, down, |one| self.is_listed(one)))?;
        self.arrange(change.clone()).then_some(change)
    }

    /// The same for a category. True if it moved.
    pub fn step_category(&self, category: &Id, down: bool) -> bool {
        let change = untrack(|| step_category(&self.arranged(), category, down));
        change.is_some_and(|change| self.arrange_category(category, change))
    }

    /// Puts a category in front of another one, or at the end.
    pub fn place_category(&self, category: &Id, before: Option<&Id>) -> bool {
        let change = untrack(|| place_category(&self.arranged(), category, before));
        self.arrange_category(category, change)
    }

    fn arrange_category(&self, category: &Id, change: Move) -> bool {
        let moved = self.arrange(change);
        if moved {
            let groups = untrack(|| self.arranged());
            let named: Vec<_> = groups.iter().filter_map(|(own, _)| own.as_ref()).collect();
            if let Some(at) = named.iter().position(|own| own.id == *category) {
                let (name, all) = (&named[at].name, named.len());
                self.shell().say(format!("{name}: {} of {all}", at + 1));
            }
        }
        moved
    }

    /// Someone who can't see the list hears where the channel went.
    fn say_place(&self, groups: &[Group], channel: &Id) {
        let said = groups.iter().find_map(|(category, held)| {
            let listed = |one: &&Channel| one.id == *channel || self.is_listed(one);
            let held: Vec<&Channel> = held.iter().filter(listed).collect();
            let at = held.iter().position(|one| one.id == *channel)?;
            let group = category.as_ref().map_or(LOOSE, |own| own.name.as_str());
            let name = self.title(held[at]);
            Some(format!("{name}: {group}, {} of {}", at + 1, held.len()))
        });
        if let Some(said) = said {
            self.shell().say(said);
        }
    }
}
