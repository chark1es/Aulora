//! Everything that waits for someone in one workspace, and the way there.

use aulora_client_chat::unread::label;
use aulora_client_notices::{Entry, Inbox};

use crate::{
    Client,
    view::{Action, Badge, Button, Row, Shape, Spot, View},
};

const NAME: &str = "For you";

fn status(inbox: &Inbox) -> Option<String> {
    let words = if inbox.as_of.is_some() {
        "You’re offline. This is how it was when you last had a connection."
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
        is_heading: false,
        badge,
        tap: Some((Action::GoTo(account, entry.place), "Open")),
    }
}

impl Client {
    pub(crate) fn for_you(&mut self, number: u64) -> View {
        let inbox = self.inbox(number).unwrap_or_default();
        let status = self.notice.clone().or_else(|| status(&inbox));
        let has_new = inbox.entries.iter().any(|entry| entry.new);
        let mut rows = vec![];
        if let Some(account) = self.accounts.account(number) {
            for entry in inbox.entries {
                let key = format!("for you {}", entry.id);
                rows.push(row(self.numbers.of(account, key), number, entry));
            }
            if inbox.more_threads {
                rows.push(Row {
                    id: self.numbers.of(account, "older threads".into()),
                    title: String::new(),
                    detail: "Older threads are in their conversations.".into(),
                    at: None,
                    is_heading: false,
                    badge: None,
                    tap: None,
                });
            }
        }
        let see = has_new.then(|| Button::other(Action::SeeAll(number), "Mark all as seen"));
        View {
            shape: Shape {
                title: NAME.into(),
                text: None,
                fields: vec![],
                buttons: see.into_iter().collect(),
                goes_back: true,
                is_list: true,
                spot: Some(Spot::ForYou(number)),
                room: None,
                picture: None,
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
        let offer = self.offer();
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
            detail: String::new(),
            at: None,
            is_heading: false,
            badge: (new > 0).then(|| Badge {
                count: Some(label(new)),
                spoken: format!("{} waiting", label(new)),
            }),
            tap: Some((Action::OpenForYou(number), "Open")),
        });
        rows
    }
}
