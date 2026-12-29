//! The threads that someone follows in a workspace: those that they wrote in, or that named
//! them. The server puts those first in which someone named them and they haven't looked yet.

use std::collections::BTreeMap;

use aulora_account::{Account, Accounts, Do, Now, Standing, Told, read};
use aulora_api::{
    Id,
    chat::{Followed, ThreadCursor, Threads as Ask},
};
use aulora_api_client::News;

use crate::{
    Client, Numbers, Pane,
    chat::{Room, many},
    pins::brief,
    rows::List,
    sections::{Outcome, Part},
    view::{Action, Badge, Face, Row, Shape, Spot, View},
};

const UNREADABLE: &str = "The server gave an answer that this app can’t read. Update the app.";

/// The list of one account, as far as it is loaded.
#[derive(Default)]
struct Known {
    items: Vec<Followed>,
    next: Option<ThreadCursor>,
    /// The question that waits for its answer, and whether that takes the place of the rest.
    asks: Option<(u64, bool)>,
    is_loaded: bool,
    problem: Option<String>,
}

#[derive(Default)]
pub(crate) struct Threads {
    known: BTreeMap<u64, Known>,
    /// The account whose list is on top. It is loaded again whenever that begins, because
    /// whoever comes back has read one of them.
    front: Option<u64>,
}

impl Threads {
    pub fn ask(&mut self, accounts: &mut Accounts, account: u64, more: bool) -> Vec<Do> {
        let known = self.known.entry(account).or_default();
        let before = known.next.clone().filter(|_| more);
        if more && before.is_none() {
            return vec![];
        }
        let Some((ticket, out)) = accounts.ask(account, &Ask { before }) else {
            return vec![];
        };
        // An older answer doesn't count any more.
        known.asks = Some((ticket, !more));
        known.problem = None;
        out
    }

    /// Everyone who began one of them.
    pub fn authors(&self, account: u64) -> impl Iterator<Item = &Id> {
        let known = self.known.get(&account).into_iter();
        known.flat_map(|known| known.items.iter().map(|one| &one.root.author))
    }
}

impl Known {
    fn take(&mut self, answer: &str, anew: bool) {
        let Some(page) = read::<Ask>(answer) else {
            self.problem = Some(UNREADABLE.into());
            return;
        };
        if anew {
            self.items.clear();
        }
        // One can move up between two pages.
        let fresh = page.items.into_iter();
        let there = |new: &Followed| self.items.iter().any(|old| old.root.id == new.root.id);
        let fresh: Vec<Followed> = fresh.filter(|new| !there(new)).collect();
        self.items.extend(fresh);
        self.next = page.next;
        self.is_loaded = true;
    }
}

impl Part for Threads {
    fn told(&mut self, accounts: &mut Accounts, told: &Told, _: Now) -> Outcome {
        let mut out = Outcome::default();
        match told {
            Told::Left { number, .. } | Told::Lapsed { number, .. } => {
                self.known.remove(number);
            }
            // The connection is there again, and somebody looks at the list.
            Told::News {
                number,
                news: News::Welcome { .. },
            } if self.front == Some(*number) => {
                out.dos = self.ask(accounts, *number, false);
            }
            Told::Answer {
                number,
                ticket,
                answer,
            } => {
                let Some(known) = self.known.get_mut(number) else {
                    return out;
                };
                let Some((_, anew)) = known.asks.take_if(|(own, _)| own == ticket) else {
                    return out;
                };
                match answer {
                    Ok(answer) => known.take(answer, anew),
                    Err(failure) => known.problem = Some(failure.message.clone()),
                }
                let authors = self.authors(*number).cloned().collect();
                out.dos = accounts.ask_names(*number, authors);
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

/// The row at the top of a workspace that leads here.
pub(crate) fn rows(account: &Account, numbers: &mut Numbers) -> Vec<Row> {
    if account.lists.standing() != Standing::Member || account.lists.name().is_none() {
        return vec![];
    }
    let mut list = List::new(account, numbers, "threads".into());
    let open = Action::OpenThreads(account.number);
    list.tap("threads", "Threads", "", open, "Open");
    list.rows
}

impl Client {
    /// Loads the list when it comes to the top, also after a thread was closed.
    pub(crate) fn follow_threads(&mut self) -> Vec<Do> {
        let is_front = self.panes.top() == Some(&Pane::Threads);
        let front = self.panes.here().copied().filter(|_| is_front);
        let threads = &mut self.sections.threads;
        if threads.front == front {
            return vec![];
        }
        threads.front = front;
        match front {
            Some(account) => threads.ask(&mut self.accounts, account, false),
            None => vec![],
        }
    }

    pub(crate) fn threads_view(&mut self, account: u64, notice: Option<String>) -> Option<View> {
        let own = self.accounts.account(account)?;
        let known = self.sections.threads.known.get(&account);
        // Access to a channel can have ended since they were loaded.
        let items = known.map_or(&[][..], |known| &known.items).iter();
        let items = items.filter_map(|one| Some((one, own.lists.channel(&one.root.channel)?)));
        let items: Vec<_> = items
            .map(|(one, channel)| (one, channel, self.face(account, &one.root.author)))
            .collect();
        let mut list = List::new(own, &mut self.numbers, "threads of".into());
        let is_empty = items.is_empty();
        for (one, channel, face) in items {
            let root = &one.root;
            let author = own.lists.called(&root.author);
            let title = format!("{author} · {}", own.lists.title(channel));
            let replies = root.replies.as_ref();
            let count = replies.map_or(0, |replies| replies.count);
            let mut detail = format!("{}\n{}", brief(own, root), many(count, "reply", "replies"));
            if one.mentioned {
                detail.push_str(" · Mentioned you");
            }
            let open = Action::OpenThread(account, root.channel.clone(), root.id.clone());
            let row = list.tap(root.id.as_str(), title, detail, open, "Open");
            row.at = Some(replies.map_or(root.at, |replies| replies.last_at));
            row.face = face.map(Face::of_author);
            row.badge = one.mentioned.then(|| Badge {
                count: None,
                spoken: "new for you".into(),
            });
        }
        let problem = known.and_then(|known| known.problem.clone());
        if problem.is_some() {
            let again = Action::OpenThreads(account);
            list.tap("again", "Try again", "", again, "Load");
        } else if known.is_some_and(|known| known.next.is_some()) {
            let more = Action::MoreThreads(account);
            list.tap("more", "Show more", "", more, "Show");
        }
        let state = if !known.is_some_and(|known| known.is_loaded) {
            Some("Loading…")
        } else if is_empty {
            Some("No threads yet. Those that you write in, or that name you, show up here.")
        } else {
            None
        };
        Some(View {
            shape: Shape {
                title: "Threads".into(),
                goes_back: true,
                is_list: true,
                spot: Some(Spot::Threads(account)),
                ..Shape::default()
            },
            status: notice.or(problem).or(state.map(str::to_owned)),
            busy: false,
            rows: list.rows,
        })
    }

    pub(crate) fn open_threads(&mut self, account: u64) -> Vec<Do> {
        self.notice = None;
        if self.panes.push(account, Pane::Threads) {
            self.spots.remove(&Spot::Threads(account));
            // It is loaded because it is on top now.
            return vec![];
        }
        self.sections
            .threads
            .ask(&mut self.accounts, account, false)
    }

    /// Goes back to the list, and not to the channel, because that is where they came from.
    pub(crate) fn open_thread(&mut self, account: u64, channel: &Id, root: &Id) {
        self.notice = None;
        let thread = Room {
            account,
            channel: channel.clone(),
            thread: Some(root.clone()),
        };
        self.panes.push(account, Pane::Room(thread));
    }
}
