//! What is unread in each channel, from one small stream for each.
use aulora_api::{
    Id,
    access::Permission,
    chat::{MAX_CHANNELS, ReadMark, Unread, UnreadCounts},
    read,
};
use aulora_client_chat::{
    ById,
    unread::{Total, Turns, total},
};
use aulora_web_client::{Link, StreamUpdate, Subscription};
use aulora_web_shell::Shared;
use aulora_web_workspace::{MISSED, Workspace, workspace};
use leptos::{prelude::*, task::spawn_local};
use std::{cell::Cell, collections::BTreeSet, time::Duration};

/// The server allows 256 streams on one connection, and open channels need
/// some too. Channels beyond this many are asked for now and then.
const FOLLOWED: usize = 180;
const ASK_AGAIN: Duration = Duration::from_secs(60);
const SOON: Duration = Duration::from_millis(300);

#[derive(Clone, Copy)]
pub struct Counts {
    workspace: Workspace,
    unread: Shared<ById<Unread>>,
    /// Which of two counts is the newer one.
    turns: StoredValue<Turns>,
    /// Grows when this account saw or followed a thread somewhere.
    threads: Shared<u32>,
    following: StoredValue<ById<Subscription>, LocalStorage>,
    asking: StoredValue<bool>,
    /// The last question about all channels got no answer.
    stale: StoredValue<bool>,
}

thread_local! {
    static COUNTS: Cell<Option<Counts>> = const { Cell::new(None) };
}

pub fn counts() -> Counts {
    COUNTS.get().expect("begin ran first")
}

pub(crate) fn begin() {
    let workspace = workspace();
    let counts = Counts {
        workspace,
        unread: Shared::new(ById::new()),
        turns: StoredValue::new(Turns::default()),
        threads: Shared::new(0),
        following: StoredValue::new_local(ById::new()),
        asking: StoredValue::new(false),
        stale: StoredValue::new(false),
    };
    COUNTS.set(Some(counts));
    aulora_web_notices::feed(counts.unread());
    let channels = workspace.channels();
    let counted = Memo::new(move |_| {
        channels.with(|channels| {
            let may =
                |permission| move |c: &&aulora_api::access::Channel| c.permissions.has(permission);
            channels
                .values()
                .filter(may(Permission::ViewChannel))
                .filter(may(Permission::ReadHistory))
                .filter(|c| !c.archived)
                .map(|c| c.id.clone())
                .collect::<BTreeSet<Id>>()
        })
    });
    Effect::new(move |_| counts.follow(&counted.get()));
    // Names of the channel or of nothing, because a mark on another device
    // changes the counts without an event for them.
    workspace.hear(move |kind, data| match kind {
        "read" => {
            if let Some(mark) = read::<ReadMark>(data) {
                counts.ask(vec![mark.id]);
            }
        }
        "threads" | MISSED => {
            counts.threads.update(|n| *n = n.wrapping_add(1));
            counts.ask_all_soon();
        }
        _ => {}
    });
    let link = workspace.shell().link();
    Effect::new(move |_| {
        if link.get() == Link::Online {
            counts.ask_rest();
        }
    });
    set_interval(move || counts.ask_rest(), ASK_AGAIN);
}

impl Counts {
    pub fn unread(&self) -> Signal<ById<Unread>> {
        self.unread.signal()
    }

    pub fn of(&self, channel: &Id) -> Option<Unread> {
        self.unread.with(|unread| unread.get(channel).cloned())
    }

    /// Something else whenever a channel has moved on: by a new message, one that was
    /// deleted, or a change of one that has replies.
    pub fn activity(&self) -> (usize, i64) {
        self.unread.with(|unread| {
            let places = unread.values().map(|one| one.cursor);
            (unread.len(), places.sum::<i64>())
        })
    }

    fn take(&self, all: &mut ById<Unread>, one: Unread, turn: u64) {
        let known = all.get(&one.channel);
        let taken = self
            .turns
            .try_update_value(|turns| turns.takes(&one, turn, known));
        if taken == Some(true) {
            all.insert(one.channel.clone(), one);
        }
    }

    /// Ask for the list of threads again when this changes.
    pub fn threads_changed(&self) -> Signal<u32> {
        self.threads.signal()
    }

    /// For the rail. What the reader hid or doesn't want to hear of doesn't count. In the
    /// first seconds nobody knows yet what that is, and then everything else counts.
    pub fn total(&self) -> Total {
        if let Some(wanted) = aulora_web_notices::in_chat() {
            return wanted;
        }
        let preferences = self.workspace.preferences();
        self.unread.with(|unread| {
            preferences.with(|preferences| {
                let hidden = |id: &Id| preferences.get(id).is_some_and(|p| p.hidden);
                total(unread.values().filter(|one| !hidden(&one.channel)))
            })
        })
    }

    fn follow(&self, channels: &BTreeSet<Id>) {
        self.following
            .update_value(|following| following.retain(|id, _| channels.contains(id)));
        self.unread
            .update(|unread| unread.retain(|id, _| channels.contains(id)));
        let new: Vec<Id> = self.unread.with_untracked(|unread| {
            channels
                .iter()
                .filter(|id| !unread.contains_key(id))
                .cloned()
                .collect()
        });
        if !new.is_empty() {
            self.ask(new);
        }
    }

    /// Asks for the counts, then follows each channel from there on.
    fn ask(&self, channels: Vec<Id>) {
        let counts = *self;
        spawn_local(async move {
            counts.answer(channels).await;
        });
    }

    /// Whether all of it was answered.
    async fn answer(self, channels: Vec<Id>) -> bool {
        let user = self.workspace.shell().user();
        let own = user.get_untracked();
        for some in channels.chunks(MAX_CHANNELS) {
            let question = UnreadCounts {
                channels: some.to_vec(),
            };
            let http = self.workspace.shell().http();
            let turn = self.turns.try_update_value(Turns::ask);
            let turn = turn.unwrap_or_default();
            // The next connection asks again.
            let Ok(found) = http.ask(&question).await else {
                return false;
            };
            if user.with_untracked(|now| *now != own) {
                // These are the counts of whoever was signed in before.
                return true;
            }
            for one in &found {
                self.subscribe(one);
            }
            let visible = self.workspace.channels();
            self.unread.update(|unread| {
                for one in found {
                    // It can be gone since the question.
                    if visible.with_untracked(|c| c.contains_key(&one.channel)) {
                        self.take(unread, one, turn);
                    }
                }
            });
        }
        true
    }

    fn subscribe(&self, from: &Unread) {
        let known = self
            .following
            .with_value(|f| f.contains_key(&from.channel) || f.len() >= FOLLOWED);
        if known {
            return;
        }
        let counts = *self;
        let stream = format!("activity:{}", from.channel);
        let live = self.workspace.shell().live();
        let subscription = live.subscribe_from(&stream, Some(from.cursor), move |update| {
            let data = match update {
                StreamUpdate::Snapshot { data, .. } => data,
                StreamUpdate::Event {
                    data: Some(data), ..
                } => data,
                _ => return,
            };
            if let Some(one) = read::<Unread>(data) {
                counts
                    .unread
                    .update(|unread| counts.take(unread, one, Turns::EVENT));
            }
        });
        self.following.update_value(|following| {
            following.insert(from.channel.clone(), subscription);
        });
    }

    fn ask_all_soon(&self) {
        if self.asking.get_value() {
            return;
        }
        self.asking.set_value(true);
        let counts = *self;
        set_timeout(
            move || {
                counts.asking.set_value(false);
                let all = counts
                    .unread
                    .with_untracked(|u| u.keys().cloned().collect());
                spawn_local(async move {
                    // A channel with a stream of its own is asked for only here.
                    counts.stale.set_value(!counts.answer(all).await);
                });
            },
            SOON,
        );
    }

    /// The channels that have no stream of their own.
    fn ask_rest(&self) {
        if self.stale.get_value() && self.workspace.online() {
            self.ask_all_soon();
        }
        let rest: Vec<Id> = self.workspace.channels().with_untracked(|channels| {
            self.following.with_value(|following| {
                let own = channels.values().filter(|c| {
                    c.permissions.has(Permission::ReadHistory)
                        && !c.archived
                        && !following.contains_key(&c.id)
                });
                own.map(|c| c.id.clone()).collect()
            })
        });
        if !rest.is_empty() && self.workspace.online() {
            self.ask(rest);
        }
    }
}
