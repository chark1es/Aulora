//! Something from another app, and where it goes. Someone chooses a conversation of any of
//! their workspaces, and finds it in the field there. Nothing is sent by itself.

use aulora_account::{Do, Entry, Now};
use aulora_api::Id;

use crate::{
    Client, Pane,
    chat::{Hint, Room},
    view::{Action, Row, Shape, Spot, View},
};

const SIGN_IN: &str = "Sign in first, then share it again.";

pub(crate) struct Sharing {
    text: Option<String>,
    files: usize,
}

impl Client {
    /// Another app shares this. Someone chooses where it goes, on top of everything that is
    /// open. It can come before the accounts are here. Another one takes the place of the
    /// first.
    ///
    /// [`Hint::Shared`] names the conversation for the files. Keep those as long as
    /// [`Client::is_sharing`] says so, and until that hint has come.
    pub fn share(&mut self, text: Option<String>, files: usize, now: Now) -> Vec<Do> {
        let text = text.map(|text| text.trim().to_owned());
        let text = text.filter(|text| !text.is_empty());
        if text.is_none() && files == 0 {
            return vec![];
        }
        self.notice = None;
        self.spots.remove(&Spot::Sharing);
        self.sharing = Some(Sharing { text, files });
        self.only_for_members();
        let mut out = vec![];
        self.settled(&mut out, now);
        out
    }

    /// Whether someone still has to choose.
    pub fn is_sharing(&self) -> bool {
        self.sharing.is_some()
    }

    /// Without an account, there is nowhere to go.
    pub(crate) fn only_for_members(&mut self) {
        let is_alone = self.accounts.is_ready() && self.accounts.signed_in().next().is_none();
        if is_alone && self.sharing.take().is_some() {
            self.tell(SIGN_IN);
        }
    }

    pub(crate) fn share_in(&mut self, account: u64, channel: &Id, now: Now) -> Vec<Do> {
        let Some(Sharing { text, files }) = self.sharing.take() else {
            return vec![];
        };
        self.notice = None;
        let mut out = vec![];
        if self.accounts.enter().is_some() {
            // Someone was adding a workspace, which would cover the conversation.
            out.extend(self.accounts.cancel());
        }
        let room = Room {
            account,
            channel: channel.clone(),
            thread: None,
        };
        out.extend(self.open_room(&room, now));
        if let Some(text) = text {
            out.extend(self.add_below(&room, text, now));
        }
        if files > 0 {
            self.hints.push(Hint::Shared(room.clone()));
        }
        self.hints.push(Hint::Write(room));
        out
    }

    /// Goes to a conversation, for a new message there. It can be open already, with something
    /// else on top.
    pub(crate) fn open_room(&mut self, room: &Room, now: Now) -> Vec<Do> {
        let account = room.account;
        let mut open = self.panes.open(&account).iter();
        if let Some(at) = open.position(|pane| pane.room() == Some(room)) {
            self.panes.settle(&account, at + 2);
            self.panes.go(Some(account));
        } else {
            self.panes.push(account, Pane::Room(room.clone()));
        }
        let mut out = vec![];
        self.settled(&mut out, now);
        self.leave_edit(room);
        out
    }

    /// Puts text below whatever is written in the field of an open conversation.
    pub(crate) fn add_below(&mut self, room: &Room, text: String, now: Now) -> Vec<Do> {
        // The caret goes behind it.
        self.carets.remove(room);
        // Nobody has wanted to send this with the rest.
        self.sending.remove(room);
        let slot = room.slot();
        self.with(room, now, |talk, now| talk.add_text(slot, text, now))
    }

    /// Where this person can write now, with their account and the group in its list.
    fn places(&self, files: usize) -> Vec<(u64, String, Entry)> {
        let mut places = vec![];
        for account in self.accounts.all().iter().filter(|own| !own.is_leaving()) {
            for group in account.lists.groups() {
                for entry in group.channels {
                    let room = Room {
                        account: account.number,
                        channel: entry.id.clone(),
                        thread: None,
                    };
                    let may = self.rights(&room, self.now, |rights| {
                        rights.send().is_ok() && (files == 0 || rights.attach().is_ok())
                    });
                    if may == Some(true) {
                        places.push((account.number, group.title.clone(), entry));
                    }
                }
            }
        }
        places
    }

    pub(crate) fn choosing_place(&mut self, notice: Option<String>) -> Option<View> {
        let files = self.sharing.as_ref()?.files;
        let places = self.places(files);
        let all = self.accounts.all();
        let mut rows: Vec<Row> = vec![];
        let mut above = None;
        for (number, group, entry) in places {
            let Some(account) = all.iter().find(|account| account.number == number) else {
                continue;
            };
            // Groups can have the same name in every workspace, so those have theirs instead.
            let heading = if all.len() > 1 {
                self.title_of(account)
            } else {
                group
            };
            let own = Some((number, heading.clone()));
            if above != own {
                rows.push(Row {
                    id: self.numbers.of(account, format!("sharing in {heading}")),
                    title: heading,
                    detail: String::new(),
                    at: None,
                    is_heading: true,
                    badge: None,
                    tap: None,
                    ..Row::default()
                });
                above = own;
            }
            rows.push(Row {
                id: self.numbers.of(account, format!("share {}", entry.id)),
                title: entry.title,
                detail: entry.detail,
                at: None,
                is_heading: false,
                badge: None,
                tap: Some((Action::ShareIn(number, entry.id), "Share here")),
                ..Row::default()
            });
        }
        let waits = all.iter().any(|account| account.lists.name().is_none());
        let status = if waits {
            Some("Loading…")
        } else if !rows.is_empty() {
            None
        } else if files > 0 {
            Some("There is no conversation where you can add files.")
        } else {
            Some("There is no conversation where you can write.")
        };
        Some(View {
            shape: Shape {
                title: "Share in…".into(),
                text: None,
                fields: vec![],
                buttons: vec![],
                goes_back: true,
                is_list: true,
                spot: Some(Spot::Sharing),
                ..Shape::default()
            },
            status: notice.or(status.map(str::to_owned)),
            busy: false,
            rows,
        })
    }
}
