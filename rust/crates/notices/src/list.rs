//! Everything that waits for someone in one account, as a list and as a number.

use std::cmp::Reverse;

use aulora_api::{
    Id, access::Channel, chat::Message, meetings::MeetingStatus, notifications::Reason,
};
use aulora_client_chat::unread::Total;

use crate::{
    Kind, Known, Place,
    account::{One, knock, lost, name, review},
    book::Deed,
    words,
};

/// One row of For you.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Names it in its account. Keep it as the key of the row.
    pub id: String,
    pub kind: Kind,
    /// Where it leads.
    pub place: Place,
    /// For the avatar.
    pub who: Option<Id>,
    pub title: String,
    /// What was written, or what it is about. Nothing while it isn't here yet.
    pub text: Option<String>,
    /// When it happened. Nothing if nobody knows, such as while the app was away.
    pub at: Option<i64>,
    /// When it begins.
    pub when: Option<i64>,
    /// How many messages it stands for.
    pub count: u32,
    /// They haven't seen it.
    pub new: bool,
    /// Their choices keep it out of the badge, such as in a muted channel.
    pub quiet: bool,
}

/// For you, in one account. New entries come first, and then the latest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Inbox {
    pub entries: Vec<Entry>,
    /// More may come. Without any entry, only this tells "not yet" from "nothing".
    pub loading: bool,
    /// The connection is gone, and this is how things were then, by the server's clock. Say so.
    pub as_of: Option<i64>,
    /// There are older threads than those here.
    pub more_threads: bool,
}

/// An entry before anyone looks at whether it is new.
fn entry(id: String, kind: Kind, place: Place, title: String) -> Entry {
    Entry {
        id,
        kind,
        place,
        who: None,
        title,
        text: None,
        at: None,
        when: None,
        count: 1,
        new: true,
        quiet: false,
    }
}

fn names_someone(message: &Message) -> bool {
    message.mentions_me || message.mentions.everyone || message.mentions.here
}

impl One {
    /// Everyone whose name the list needs.
    pub(crate) fn people(&self) -> Vec<Id> {
        let words = self.words.values().flat_map(|(_, messages)| messages);
        let said = self.said.values().chain(words).map(|one| &one.author);
        let roots = self.threads.iter().map(|one| &one.root.author);
        let items = self.book.iter().flat_map(|book| &book.items);
        let items = items.filter_map(|item| item.who.as_ref());
        let doors = self.knocks.values().flatten().map(|one| &one.user);
        let all = said.chain(roots).chain(items).chain(doors);
        let mut all: Vec<Id> = all.cloned().collect();
        all.sort();
        all.dedup();
        all
    }

    /// What isn't in the chat.
    fn others(&self, account: &dyn Known, now: i64) -> Vec<Entry> {
        let mut all = vec![];
        let Some(book) = &self.book else { return all };
        let workspace = self.choices.effective(None, now);
        let quiet = !workspace.wants(Reason::Mention);
        for item in &book.items {
            let who = item
                .who
                .as_ref()
                .map_or("Someone", |who| name(account, who));
            let title = words::deed(who, item.deed);
            let reason = match item.deed {
                Deed::Commented => Reason::Follow,
                _ => Reason::Mention,
            };
            let text = match &item.place {
                Place::Card { card, .. } => self.cards.get(card).map(|title| words::cut(title)),
                Place::Channel { channel, .. } => words::place(account, channel, false),
                _ => None,
            };
            let effective = self.choices.effective(item.place.channel(), now);
            all.push(Entry {
                who: item.who.clone(),
                text,
                at: (!item.late).then_some(item.at),
                new: !book.is_seen(&item.id, item.at),
                quiet: !effective.wants(reason),
                ..entry(item.id.clone(), item.kind, item.place.clone(), title)
            });
        }
        // These are there for as long as the server says so. Once seen, they stay seen.
        let mut add = |found: Entry| {
            let new = !book.is_seen(&found.id, 0);
            all.push(Entry { new, ..found });
        };
        for (id, meeting) in self.meetings.iter() {
            let place = Place::Meeting {
                meeting: id.clone(),
            };
            let named = meeting.people.contains(&self.me) || !meeting.roles.is_empty();
            let found = match meeting.status {
                MeetingStatus::Open if meeting.invited => Entry {
                    text: Some("Open now".into()),
                    at: Some(meeting.opens_at),
                    ..entry(
                        format!("meeting:{id}:open"),
                        Kind::Meeting,
                        place,
                        words::cut(&meeting.title),
                    )
                },
                MeetingStatus::Scheduled
                    if meeting.invited && named && meeting.created_by != self.me =>
                {
                    Entry {
                        text: Some("You are invited".into()),
                        who: Some(meeting.created_by.clone()),
                        ..entry(
                            format!("meeting:{id}:{}", meeting.starts_at),
                            Kind::Meeting,
                            place,
                            words::cut(&meeting.title),
                        )
                    }
                }
                _ => continue,
            };
            add(Entry {
                when: Some(meeting.starts_at),
                quiet,
                ..found
            });
        }
        for one in self.knocks.values().flatten() {
            let place = Place::Meeting {
                meeting: one.meeting.clone(),
            };
            let title = format!("{} wants to join", name(account, &one.user));
            let meeting = self.meetings.get(&one.meeting);
            add(Entry {
                who: Some(one.user.clone()),
                text: meeting.map(|meeting| words::cut(&meeting.title)),
                at: Some(one.requested_at),
                quiet,
                ..entry(knock(one), Kind::Knock, place, title)
            });
        }
        for one in self.queue.iter().flatten() {
            let item = &one.item;
            let place = Place::Review {
                repository: item.repository.clone(),
                number: item.number,
            };
            let about = format!("{}#{}: {}", item.repository, item.number, item.title);
            add(Entry {
                text: Some(words::cut(&about)),
                quiet: quiet || self.choices.no_reviews(),
                ..entry(
                    review(item),
                    Kind::Review,
                    place,
                    words::waits(one.reason).into(),
                )
            });
        }
        for one in self.connections.iter().flatten() {
            let Some(id) = lost(one) else { continue };
            let service = words::service(one.service);
            add(Entry {
                quiet: quiet || self.choices.no_connections(),
                ..entry(
                    id,
                    Kind::Connection,
                    Place::Connections,
                    format!("{service} has to be connected again"),
                )
            });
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
            add(Entry {
                text: (!rest.is_empty()).then(|| words::cut(&rest.join(" "))),
                at: Some(one.at),
                quiet: true,
                ..entry(
                    format!("file:{}:{}", one.id, one.at),
                    Kind::File,
                    place,
                    title,
                )
            });
        }
        all
    }

    /// What waits in the channels and conversations.
    fn messages(&self, account: &dyn Known, now: i64) -> Vec<Entry> {
        let mut all = vec![];
        for (channel, (seen, messages)) in self.words.iter() {
            let Some(own) = account.lists().channel(channel) else {
                continue;
            };
            let effective = self.choices.effective(Some(channel), now);
            let whole = Place::Channel {
                channel: channel.clone(),
                message: None,
            };
            let (_, unread, mentions, last_at) = *seen;
            if own.kind.is_direct() {
                let last = messages.last();
                all.push(Entry {
                    who: last.map(|message| message.author.clone()),
                    text: last.map(words::text),
                    at: last_at,
                    count: unread,
                    quiet: !effective.wants(Reason::Message),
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
        let threads = self.threads.iter().filter_map(|one| {
            let root = &one.root;
            account.lists().channel(&root.channel)?;
            let effective = self.choices.effective(Some(&root.channel), now);
            let said = self.said.get(&root.id);
            let shown = said.unwrap_or(root);
            let place = words::place(account, &root.channel, true);
            let place = place.as_deref().unwrap_or("a thread");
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
                    words::from(name(account, &shown.author), Some(place)),
                )
            })
        });
        threads.collect()
    }

    pub(crate) fn inbox(&self, account: &dyn Known, now: i64) -> Inbox {
        let mut entries = self.messages(account, now);
        entries.extend(self.replies(account, now));
        entries.extend(self.others(account, now));
        entries.sort_by_key(|one| (!one.new, Reverse(one.at)));
        let online = account.is_online();
        Inbox {
            entries,
            loading: online && self.is_loading(),
            as_of: self.heard.filter(|_| !online),
            more_threads: self.more_threads,
        }
    }

    /// What isn't in the chat and is new, for "mark all as seen".
    pub(crate) fn new_others(&self, account: &dyn Known, now: i64) -> Vec<String> {
        let all = self.others(account, now).into_iter();
        all.filter(|one| one.new).map(|one| one.id).collect()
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
            total.for_you += if channel.kind.is_direct() && effective.wants(Reason::Message) {
                counts.unread.max(mentions)
            } else {
                mentions
            };
            total.for_you += count(effective.wants(Reason::Mention), counts.threads);
            total.activity |= counts.unread > 0 && effective.wants(Reason::Message);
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
