//! Who is in a conversation: its own people, or those who joined a private channel. Everybody who
//! sees a channel may know that. The settings of a channel show it too, but only to those who can
//! change it. A public channel has no list of its own, because everybody can read there.

use std::collections::{BTreeMap, BTreeSet};

use aulora_account::{Account, Accounts, Do, Now, Standing, Told, read};
use aulora_api::{
    Id,
    access::{ChannelMembers, Cursor},
    people::Status,
};
use aulora_api_client::News;
use aulora_people::{People, name, words};

use super::{Act, Pane, action, face, listing, open, person_row, time};
use crate::{
    Client, Numbers, channels,
    chat::Hint,
    rows::List,
    sections::{Outcome, Part},
    view::{Spot, View},
};

const UNREADABLE: &str = "The server gave an answer that this app can’t read. Update the app.";
const GONE: &str = "This isn’t here, or you can’t open it any more.";

/// The list of one channel, as far as it is loaded.
#[derive(Default)]
struct Known {
    items: Vec<Id>,
    next: Option<Cursor>,
    /// The question that waits for its answer, and whether that takes the place of the rest.
    asks: Option<(u64, bool)>,
    is_loaded: bool,
    problem: Option<String>,
}

impl Known {
    fn take(&mut self, answer: &str, anew: bool) {
        let Some(page) = read::<ChannelMembers>(answer) else {
            self.problem = Some(UNREADABLE.into());
            return;
        };
        if anew {
            self.items.clear();
        }
        // Whoever comes again meanwhile stands only where they were first.
        for user in page.items {
            if !self.items.contains(&user) {
                self.items.push(user);
            }
        }
        self.next = page.next;
        self.is_loaded = true;
    }
}

/// The channels whose list is open, by their account.
#[derive(Default)]
pub(crate) struct Inside(BTreeMap<(u64, Id), Known>);

impl Inside {
    fn ask(&mut self, accounts: &mut Accounts, account: u64, channel: &Id, more: bool) -> Vec<Do> {
        let known = self.0.entry((account, channel.clone())).or_default();
        let before = known.next.clone().filter(|_| more);
        if more && before.is_none() {
            return vec![];
        }
        let question = ChannelMembers {
            channel: channel.clone(),
            before,
        };
        let Some((ticket, out)) = accounts.ask(account, &question) else {
            return vec![];
        };
        // An older answer doesn't count any more.
        known.asks = Some((ticket, !more));
        known.problem = None;
        out
    }

    fn known(&self, account: u64, channel: &Id) -> Option<&Known> {
        self.0.get(&(account, channel.clone()))
    }
}

impl Part for Inside {
    fn told(&mut self, accounts: &mut Accounts, told: &Told, _: Now) -> Outcome {
        let mut out = Outcome::default();
        match told {
            Told::Left { number, .. } => self.0.retain(|(own, _), _| own != number),
            // The connection is there again, and somebody looks at the list.
            Told::News {
                number,
                news: News::Welcome { .. },
            } => {
                let open = self.0.keys().filter(|(own, _)| own == number);
                let open: Vec<Id> = open.map(|(_, channel)| channel.clone()).collect();
                for channel in open {
                    out.dos.extend(self.ask(accounts, *number, &channel, false));
                }
            }
            Told::Answer {
                number,
                ticket,
                answer,
            } => {
                for ((own, _), known) in &mut self.0 {
                    if own != number {
                        continue;
                    }
                    let Some((_, anew)) = known.asks.take_if(|(own, _)| own == ticket) else {
                        continue;
                    };
                    match answer {
                        Ok(answer) => known.take(answer, anew),
                        Err(failure) => known.problem = Some(failure.message.clone()),
                    }
                    break;
                }
            }
            _ => {}
        }
        out
    }

    fn wake(&self) -> Option<u64> {
        None
    }

    fn tick(&mut self, _: &mut Accounts, _: Now) -> Outcome {
        Outcome::default()
    }

    fn is_busy(&self) -> bool {
        false
    }

    fn pause(&mut self, _: &mut Accounts, _: Now) -> Outcome {
        Outcome::default()
    }

    fn is_resting(&self) -> bool {
        false
    }

    fn go_on(&mut self, _: &mut Accounts, _: Now) -> Outcome {
        Outcome::default()
    }
}

/// The list that belongs to a conversation. Nothing for somebody who sees no list of people here.
pub(crate) fn members_of(account: &Account, channel: &Id) -> Option<Pane> {
    if account.lists.standing() != Standing::Member {
        return None;
    }
    let own = account.lists.channel(channel)?;
    Some(if own.private || own.kind.is_direct() {
        Pane::In(channel.clone())
    } else {
        Pane::Members
    })
}

/// Everyone in it, in no order. Nothing before the server has said that.
pub(super) fn who<'a>(account: &'a Account, inside: &'a Inside, channel: &Id) -> Option<&'a [Id]> {
    let own = account.lists.channel(channel)?;
    if own.kind.is_direct() {
        return Some(&own.people);
    }
    let known = inside.known(account.number, channel)?;
    known.is_loaded.then_some(known.items.as_slice())
}

pub(super) fn view(
    account: &Account,
    numbers: &mut Numbers,
    people: &People,
    inside: &Inside,
    channel: &Id,
    now: Now,
) -> View {
    let number = account.number;
    let mut list = List::new(account, numbers, format!("members of {channel}"));
    if account.lists.channel(channel).is_none() {
        let mut view = listing("Members", None, list);
        view.status = Some(GONE.to_owned());
        return view;
    }
    let known = inside.known(number, channel);
    let who = who(account, inside, channel);
    let mut all: Vec<(&Id, &str)> = vec![];
    for user in who.unwrap_or_default() {
        let person = people.person(user).map(name);
        all.push((user, person.unwrap_or_else(|| account.lists.called(user))));
    }
    all.sort_by_cached_key(|(user, called)| (called.to_lowercase(), (*user).clone()));
    let is_here = |user: &Id| {
        let presence = people.presence(user)?;
        Some(presence.status != Status::Offline)
    };
    let add = |user: &Id, called: &str, list: &mut List<'_>| {
        if let Some(person) = people.person(user) {
            person_row(account, people, person, time(account, now), list);
            return;
        }
        let to = open(number, Pane::Person(user.clone()));
        let row = list.tap(&format!("person {user}"), called, "", to, "Open profile");
        row.face = Some(face(account, people, user, called));
    };
    if all.iter().all(|(user, _)| is_here(user).is_some()) {
        let has_more = known.is_some_and(|known| known.next.is_some());
        for (here, title) in [(true, "Here now"), (false, words::status(Status::Offline))] {
            let part = all.iter().filter(|(user, _)| is_here(user) == Some(here));
            let part: Vec<_> = part.collect();
            if part.is_empty() {
                continue;
            }
            // Those that aren't loaded yet would be missing in the number.
            list.heading(if has_more {
                title.to_owned()
            } else {
                format!("{title}, {}", part.len())
            });
            for (user, called) in part {
                add(user, called, &mut list);
            }
        }
    } else {
        // Nobody is said to be away before that is known.
        for (user, called) in &all {
            add(user, called, &mut list);
        }
    }
    let problem = known.and_then(|known| known.problem.clone());
    let load = |more| action(number, Act::Inside(channel.clone(), more));
    if problem.is_some() {
        list.tap("again", "Try again", "", load(false), "Load");
    } else if known.is_some_and(|known| known.next.is_some()) {
        list.tap("more", "Show more", "", load(true), "Show");
    }
    let state = if who.is_none() {
        Some("Loading…")
    } else if !account.is_online() {
        Some("You’re offline, so this list can be old.")
    } else if all.is_empty() {
        Some("Nobody has joined this channel.")
    } else {
        None
    };
    let mut view = listing("Members", Some(Spot::Inside(number)), list);
    view.status = problem.or(state.map(str::to_owned));
    view
}

impl Client {
    /// Loads the lists that are open, and forgets the others.
    pub(crate) fn follow_inside(&mut self) -> Vec<Do> {
        let mut open = BTreeSet::new();
        for own in self.accounts.all() {
            for pane in self.panes.open(&own.number) {
                let crate::Pane::People(Pane::In(channel)) = pane else {
                    continue;
                };
                let known = own.lists.channel(channel);
                // A conversation brings its people along.
                if known.is_some_and(|channel| !channel.kind.is_direct()) {
                    open.insert((own.number, channel.clone()));
                }
            }
        }
        let inside = &mut self.sections.inside;
        inside.0.retain(|own, _| open.contains(own));
        let mut out = vec![];
        for (account, channel) in open {
            if inside.known(account, &channel).is_none() {
                out.extend(inside.ask(&mut self.accounts, account, &channel, false));
            }
        }
        out
    }

    pub(super) fn load_inside(&mut self, account: u64, channel: &Id, more: bool) -> Vec<Do> {
        let inside = &mut self.sections.inside;
        inside.ask(&mut self.accounts, account, channel, more)
    }

    /// Someone swiped from a conversation to its members, or chose them in its menu.
    pub(crate) fn open_beside(&mut self, account: u64, channel: &Id, now: Now) -> Vec<Do> {
        self.panes.cut_in(&account, channels::is_menu);
        let own = self.accounts.account(account);
        match own.and_then(|own| members_of(own, channel)) {
            Some(pane) => {
                self.hints.push(Hint::Tick);
                self.people_act(account, &Act::Open(pane), now)
            }
            None => vec![],
        }
    }
}
