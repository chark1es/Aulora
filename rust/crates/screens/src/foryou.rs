//! Everything that waits for someone in one workspace, and the way there.

use aulora_client_chat::unread::label;
use aulora_client_notices::{Entry, Inbox};

use crate::{
    Client,
    view::{Action, Badge, Button, Face, Row, Shape, Spot, View},
};

const NAME: &str = "For you";

/// How long ago that was, roughly. The app writes exact times, and this only says how old a list
/// is.
fn ago(at: i64, now: i64) -> String {
    const MINUTE: i64 = 60_000;
    let minutes = (now - at).max(0) / MINUTE;
    let (count, unit) = match minutes {
        0 => return "a moment ago".into(),
        1..60 => (minutes, "minute"),
        60..1440 => (minutes / 60, "hour"),
        _ => (minutes / 1440, "day"),
    };
    let end = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{end} ago")
}

fn status(inbox: &Inbox, now: i64) -> Option<String> {
    let words = if let Some(at) = inbox.as_of {
        return Some(format!(
            "You’re offline. This is how it was {}.",
            ago(at, now)
        ));
    } else if !inbox.entries.is_empty() {
        return None;
    } else if inbox.loading {
        "Loading…"
    } else {
        "Nothing waits for you."
    };
    Some(words.into())
}

fn row(id: i64, account: u64, entry: Entry) -> Row {
    let count = (entry.count > 1).then(|| label(entry.count));
    let badge = entry.new.then(|| Badge {
        spoken: match &count {
            Some(count) => format!("{count} new"),
            None => "new".into(),
        },
        count,
    });
    Row {
        id,
        title: entry.title,
        detail: entry.text.unwrap_or_default(),
        at: entry.when.or(entry.at),
        badge,
        face: entry
            .who
            .zip(entry.name)
            .map(|(who, name)| Face::new(&who, &name)),
        tap: Some((Action::GoTo(account, entry.place, entry.id), "Open")),
        ..Row::default()
    }
}

impl Client {
    pub(crate) fn for_you(&mut self, number: u64) -> View {
        let inbox = self.inbox(number).unwrap_or_default();
        let now = self.now.unix;
        let status = self.notice.clone().or_else(|| status(&inbox, now));
        let mut new = inbox.entries.iter();
        let has_new = new.any(|entry| entry.new && entry.can_be_seen);
        let mut rows = vec![];
        if let Some(account) = self.accounts.account(number) {
            for entry in inbox.entries {
                let key = format!("for you {}", entry.id);
                rows.push(row(self.numbers.of(account, key), number, entry));
            }
            if inbox.more_threads {
                let online = inbox.as_of.is_none() && !inbox.loading_threads;
                let older = (Action::OlderThreads(number), "Load");
                let title = if inbox.loading_threads {
                    "Loading older threads…"
                } else {
                    "Older threads"
                };
                rows.push(Row {
                    id: self.numbers.of(account, "older threads".into()),
                    title: title.into(),
                    tap: online.then_some(older),
                    ..Row::default()
                });
            }
        }
        let see = has_new.then(|| Button::other(Action::SeeAll(number), "Mark all as seen"));
        View {
            shape: Shape {
                title: NAME.into(),
                buttons: see.into_iter().collect(),
                goes_back: true,
                is_list: true,
                spot: Some(Spot::ForYou(number)),
                ..Shape::default()
            },
            status,
            busy: false,
            rows,
        }
    }

    /// What stands above the channels of a workspace. Nothing until the app wants notices.
    pub(crate) fn above_channels(&mut self, number: u64) -> Vec<Row> {
        let Some(inbox) = self.inbox(number) else {
            return vec![];
        };
        let offer = self.offer(number);
        let Some(account) = self.accounts.account(number) else {
            return vec![];
        };
        // Someone who isn't in the workspace has no list, and those who are have a name for it.
        if account.lists.name().is_none() {
            return vec![];
        }
        let mut rows = vec![];
        for (key, row) in offer.into_iter().flatten() {
            let id = self.numbers.of(account, key.into());
            rows.push(Row { id, ..row });
        }
        let new = inbox
            .entries
            .iter()
            .filter(|entry| entry.new && !entry.quiet);
        let new = u32::try_from(new.count()).unwrap_or(u32::MAX);
        rows.push(Row {
            id: self.numbers.of(account, "for you".into()),
            title: NAME.into(),
            badge: (new > 0).then(|| Badge {
                count: Some(label(new)),
                spoken: format!("{} waiting", label(new)),
            }),
            tap: Some((Action::OpenForYou(number), "Open")),
            ..Row::default()
        });
        rows
    }
}
