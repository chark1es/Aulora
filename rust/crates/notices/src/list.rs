//! Everything that waits for someone in one account, as a list and as a number.

use std::cmp::Reverse;

use aulora_api::{
    Id,
    access::Channel,
    chat::Message,
    github,
    notifications::{NoticeKind, Reason},
};
use aulora_client_chat::unread::Total;

use serde::{Deserialize, Serialize};

use crate::{
    Kind, Known, Place,
    account::{One, is_nameless, knock, lost, name, review},
    short::object,
    table::sort,
    words,
};

/// One row of For you.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    /// Names it in its account. Keep it as the key of the row.
    pub id: String,
    pub kind: Kind,
    /// Where it leads.
    pub place: Place,
    /// For the picture, and what they are called.
    pub who: Option<Id>,
    pub name: Option<String>,
    pub title: String,
    /// What was written, or what it is about. Nothing while it isn't here yet.
    pub text: Option<String>,
    /// When it happened. Nothing if nobody knows.
    pub at: Option<i64>,
    /// When it begins.
    pub when: Option<i64>,
    /// How many messages it stands for.
    pub count: u32,
    /// They haven't seen it.
    pub new: bool,
    /// Their choices keep it out of the badge, such as in a muted channel.
    pub quiet: bool,
    /// Whether [`Notices::see`](crate::Notices::see) can do something. Whoever is at the door
    /// of a meeting is new until someone answers, and messages need a connection.
    pub can_be_seen: bool,
    /// The server's entry for it, and when that was new.
    pub(crate) mark: Option<(Id, i64)>,
}
object!(Entry {
    id: "id",
    kind: "kind",
    place: "place",
    who: "who",
    name: "name",
    title: "title",
    text: "text",
    at: "at",
    when: "when",
    count: "count",
    new: "new",
    quiet: "quiet",
    can_be_seen: "canBeSeen",
    mark: "mark",
});

/// For you, in one account. New entries come first, and then the latest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inbox {
    pub entries: Vec<Entry>,
    /// More may come. Without any entry, only this tells "not yet" from "nothing".
    pub loading: bool,
    /// The connection is gone, and this is how things were then, by the server's clock. It can be
    /// from an earlier run of the app. Say so.
    pub as_of: Option<i64>,
    /// There are older threads than those here: see [`Notices::older`](crate::Notices::older).
    pub more_threads: bool,
    /// They are on their way.
    pub loading_threads: bool,
}

/// An entry before anyone looks at whether it is new.
pub(crate) fn entry(id: String, kind: Kind, place: Place, title: String) -> Entry {
    Entry {
        id,
        kind,
        place,
        who: None,
        name: None,
        title,
        text: None,
        at: None,
        when: None,
        count: 1,
        new: true,
        quiet: false,
        can_be_seen: true,
        mark: None,
    }
}

/// Whether it has no mark of the chat's own.
pub(crate) fn is_beside_chat(kind: Kind) -> bool {
    !matches!(kind, Kind::Message | Kind::Mention | Kind::Thread)
}

fn names_someone(message: &Message) -> bool {
    message.mentions_me || message.mentions.everyone || message.mentions.here
}

impl One {
    /// Everyone whose name the list needs.
    pub(crate) fn people(&self) -> Vec<Id> {
        let words = self.words.values().flat_map(|own| &own.messages);
        let said = self.said.values().filter_map(|said| said.message.as_ref());
        let said = said.chain(words).map(|one| &one.author);
        let threads = self.threads.iter().chain(self.older.iter().flatten());
        let roots = threads.map(|one| &one.root.author);
        let waits = self.waits.iter().flatten();
        let items = waits.clone().filter_map(|one| one.by.as_ref());
        let meetings = waits.filter_map(|one| self.meeting_of(&one.subject));
        let hosts = meetings.map(|meeting| &meeting.created_by);
        let doors = self.knocks.values().flatten().map(|one| &one.user);
        let all = said.chain(roots).chain(items).chain(hosts).chain(doors);
        let mut all: Vec<Id> = all.cloned().collect();
        sort(&mut all, |a, b| a < b);
        all.dedup();
        all
    }

    /// What isn't in the chat.
    pub(crate) fn others(&self, account: &dyn Known, now: i64) -> Vec<Entry> {
        let workspace = self.choices.effective(None, now);
        let quiet = !workspace.wants(Reason::Mention);
        let mut all = self.waiting_rows(account, now);
        for one in self.knocks.values().flatten() {
            let place = Place::Meeting {
                meeting: one.meeting.clone(),
            };
            let title = format!("{} wants to join", name(account, &one.user));
            let meeting = self.meetings.get(&one.meeting);
            all.push(Entry {
                can_be_seen: false,
                who: Some(one.user.clone()),
                text: meeting.map(|meeting| words::cut(&meeting.title)),
                at: Some(one.requested_at),
                quiet,
                ..entry(knock(one), Kind::Knock, place, title)
            });
        }
        // What is there for several reasons is one row, with the first of them.
        let reasons = [
            github::Reason::ReviewRequested,
            github::Reason::ChangesRequested,
            github::Reason::Assigned,
        ];
        let queue = self.queue.as_deref().unwrap_or_default();
        let queue = reasons
            .into_iter()
            .flat_map(|reason| queue.iter().filter(move |one| one.reason == reason));
        let mut reviews = vec![];
        for one in queue {
            let item = &one.item;
            let id = review(item);
            if reviews.contains(&id) {
                continue;
            }
            reviews.push(id.clone());
            let place = Place::Review {
                repository: item.repository.clone(),
                number: item.number,
            };
            let about = format!("{}#{}: {}", item.repository, item.number, item.title);
            let row = Entry {
                text: Some(words::cut(&about)),
                quiet: quiet || self.choices.no_reviews(),
                ..entry(id, Kind::Review, place, words::waits(one.reason).into())
            };
            let waits = self.wait_for(NoticeKind::Review, one.entry.as_ref());
            all.push(self.marked(row, waits));
        }
        for one in self.connections.iter().flatten() {
            let Some(id) = lost(one) else { continue };
            let service = words::service(one.service);
            let row = Entry {
                quiet: quiet || self.choices.no_connections(),
                ..entry(
                    id,
                    Kind::Connection,
                    Place::Connections,
                    format!("{service} has to be connected again"),
                )
            };
            let waits = self.wait_for(NoticeKind::Connection, one.id.as_ref());
            all.push(self.marked(row, waits));
        }
        for one in &self.files {
            let place = Place::File {
                file: one.file.clone(),
            };
            let mut lines = one.lines.iter();
            let title = lines
                .next()
                .map_or("A file needs you".into(), |line| words::cut(line));
            let rest: Vec<&str> = lines.map(String::as_str).collect();
            // The server sends none of these to a phone, so they aren't in the badge either.
            let row = Entry {
                text: (!rest.is_empty()).then(|| words::cut(&rest.join(" "))),
                at: Some(one.at),
                quiet: true,
                ..entry(format!("file:{}", one.id), Kind::File, place, title)
            };
            let waits = self.wait_for(NoticeKind::File, one.entry.as_ref());
            all.push(self.marked(row, waits));
        }
        all
    }

    /// What waits in the channels and conversations.
    fn messages(&self, account: &dyn Known, now: i64) -> Vec<Entry> {
        let mut all = vec![];
        for (channel, here) in self.words.iter() {
            let Some(own) = account.lists().channel(channel) else {
                continue;
            };
            let effective = self.choices.effective(Some(channel), now);
            let whole = Place::Channel {
                channel: channel.clone(),
                message: None,
            };
            let (seen, messages) = (here.seen, &here.messages);
            let (unread, mentions, last_at) = (seen.unread, seen.mentions, seen.last_at);
            if own.kind.is_direct() {
                let last = messages.last();
                all.push(Entry {
                    who: last.map(|message| message.author.clone()),
                    text: last.map(words::text),
                    at: last_at,
                    count: unread,
                    quiet: !effective.wants(Reason::unnamed(true, false)),
                    ..entry(
                        format!("channel:{channel}"),
                        Kind::Message,
                        // To the first that they haven't read.
                        messages
                            .first()
                            .map_or(whole, |first| at(channel, &first.id)),
                        account.lists().title(own),
                    )
                });
                continue;
            }
            let place = place(account, own);
            let mut found = 0;
            for message in messages.iter().filter(|message| names_someone(message)) {
                found += 1;
                let reason = if message.mentions_me {
                    Reason::Mention
                } else {
                    Reason::Broadcast
                };
                all.push(Entry {
                    who: Some(message.author.clone()),
                    text: Some(words::text(message)),
                    at: Some(message.at),
                    quiet: !effective.wants(reason),
                    ..entry(
                        format!("message:{}", message.id),
                        Kind::Mention,
                        at(channel, &message.id),
                        words::from(name(account, &message.author), Some(&place)),
                    )
                });
            }
            // Before their words are here, and beyond the first hundred messages.
            let rest = mentions.saturating_sub(found);
            if rest > 0 {
                let what = if rest == 1 { "mention" } else { "mentions" };
                all.push(Entry {
                    at: last_at,
                    count: rest,
                    quiet: !effective.wants(Reason::Mention),
                    ..entry(
                        format!("channel:{channel}"),
                        Kind::Mention,
                        whole,
                        format!("{rest} {what} in {place}"),
                    )
                });
            }
        }
        all
    }

    fn replies(&self, account: &dyn Known, now: i64) -> Vec<Entry> {
        let all = self.threads.iter().chain(self.older.iter().flatten());
        let threads = all.filter_map(|one| {
            let root = &one.root;
            account.lists().channel(&root.channel)?;
            let effective = self.choices.effective(Some(&root.channel), now);
            let said = self.said.get(&root.id);
            let said = said.and_then(|said| said.message.as_ref());
            let shown = said.unwrap_or(root);
            let place = words::place(account, &root.channel, true);
            let place = place.as_deref().unwrap_or("a thread");
            let who = if shown.author == self.me {
                "You"
            } else {
                name(account, &shown.author)
            };
            Some(Entry {
                who: Some(shown.author.clone()),
                text: Some(words::text(shown)),
                at: root.replies.as_ref().map(|replies| replies.last_at),
                count: root.replies.as_ref().map_or(0, |replies| replies.count),
                new: one.mentioned,
                quiet: !effective.wants(Reason::Mention),
                ..entry(
                    format!("thread:{}", root.id),
                    Kind::Thread,
                    Place::Thread {
                        channel: root.channel.clone(),
                        thread: root.id.clone(),
                        message: said.map(|message| message.id.clone()),
                    },
                    words::from(who, Some(place)),
                )
            })
        });
        threads.collect()
    }

    /// New ones first, and then the latest.
    pub(crate) fn live_rows(&self, account: &dyn Known, now: i64) -> Vec<Entry> {
        let called = |who: &Id| (!is_nameless(account, who)).then(|| name(account, who).to_owned());
        let mut rows = self.messages(account, now);
        rows.extend(self.replies(account, now));
        rows.extend(self.others(account, now));
        for row in &mut rows {
            row.name = row.who.as_ref().and_then(called);
        }
        let place = |one: &Entry| (!one.new, Reverse(one.at));
        sort(&mut rows, |a, b| place(a) < place(b));
        rows
    }

    pub(crate) fn inbox(&self, account: &dyn Known, now: i64) -> Inbox {
        let online = account.is_online();
        let kept = self.kept_rows();
        let as_of = if kept.is_some() {
            self.kept.at
        } else {
            self.heard
        };
        Inbox {
            entries: kept.unwrap_or_else(|| self.live_rows(account, now)),
            loading: online && self.is_loading(),
            as_of: as_of.filter(|_| !online),
            more_threads: self.settled && self.next.is_some(),
            loading_threads: self.is_loading_older(),
        }
    }

    /// The badge of this account. Nothing before it is known what the person wants to hear of.
    pub(crate) fn waiting(&self, account: &dyn Known, now: i64) -> Total {
        let mut total = self.in_chat(account, now);
        if self.choices.is_known() {
            let others = self.others(account, now).into_iter();
            let others = others.filter(|one| one.new && !one.quiet).count();
            total.for_you += u32::try_from(others).unwrap_or(u32::MAX);
        }
        total
    }

    /// The part of it that is in channels and conversations.
    pub(crate) fn in_chat(&self, account: &dyn Known, now: i64) -> Total {
        let mut total = Total::default();
        if !self.choices.is_known() {
            return total;
        }
        let current = self.choices.current();
        for channel in account.lists().channels() {
            let Some(counts) = account.unread(&channel.id) else {
                continue;
            };
            if account.lists().is_hidden(&channel.id) {
                continue;
            }
            let effective = current.effective(Some(&channel.id), now);
            let named = counts.mentions.saturating_sub(counts.mass_mentions);
            let count = |wanted: bool, count: u32| if wanted { count } else { 0 };
            let everyone = effective.wants(Reason::Broadcast);
            let mentions = count(effective.wants(Reason::Mention), named)
                + count(everyone, counts.mass_mentions);
            let direct = channel.kind.is_direct();
            let unnamed = effective.wants(Reason::unnamed(direct, false));
            total.for_you += if direct && unnamed {
                counts.unread.max(mentions)
            } else {
                mentions
            };
            total.for_you += count(effective.wants(Reason::Mention), counts.threads);
            total.activity |= counts.unread > 0 && unnamed;
        }
        total
    }
}

fn at(channel: &Id, message: &Id) -> Place {
    Place::Channel {
        channel: channel.clone(),
        message: Some(message.clone()),
    }
}

/// How a channel is named in a sentence.
fn place(account: &dyn Known, channel: &Channel) -> String {
    let place = words::place(account, &channel.id, false);
    place.unwrap_or_else(|| account.lists().title(channel))
}
