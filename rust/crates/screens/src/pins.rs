//! The pinned messages of a conversation, the newest pin first. `aulora-conversation` has the
//! list, and keeps it right while the conversation is open.

use aulora_account::{Account, Do, Now};
use aulora_api::{Id, chat::Message};
use aulora_conversation::Conversation;

use crate::{
    Client, Pane, channels,
    chat::{GONE, Room, many},
    finding::excerpt,
    rows::List,
    text,
    view::{Action, Face, Shape, View},
};

/// What a message says, short and on one line, for a list that leads to it.
pub(crate) fn brief(account: &Account, message: &Message) -> String {
    let body = message.body.as_deref().unwrap_or_default();
    let (text, _) = text::draw(&account.lists, &account.kept.user, body, &message.mentions);
    let text = excerpt(&text, "");
    if !text.is_empty() {
        return text;
    }
    match message.attachments.len() {
        0 => "This message is empty or was deleted.".into(),
        count => many(count as u32, "file", "files"),
    }
}

impl Client {
    /// Also from the menu of a channel, whose conversation isn't open then.
    pub(crate) fn open_pins(&mut self, account: u64, channel: &Id, now: Now) -> Vec<Do> {
        self.notice = None;
        self.panes.cut_in(&account, channels::is_menu);
        let room = Room {
            account,
            channel: channel.clone(),
            thread: None,
        };
        self.panes.push(account, Pane::Pins(room.clone()));
        let mut out = self.sync(now);
        out.extend(self.ask_pins(&room, false, now));
        out
    }

    pub(crate) fn ask_pins(&mut self, room: &Room, more: bool, now: Now) -> Vec<Do> {
        self.with(room, now, |talk, now| talk.pins(more, now))
    }

    pub(crate) fn pins_view(&mut self, room: &Room, notice: Option<String>) -> Option<View> {
        let own = self.accounts.account(room.account)?;
        let talk = self.rooms.get(room.account, &room.channel);
        let is_gone = talk.is_none_or(Conversation::is_closed);
        let pinned = talk.map(Conversation::pinned);
        let messages = pinned.map_or(&[][..], |pinned| &pinned.messages);
        let faces: Vec<_> = messages
            .iter()
            .map(|message| self.face(room.account, &message.author))
            .collect();
        let screen = format!("pins {}", room.channel);
        let mut list = List::new(own, &mut self.numbers, screen);
        for (message, face) in messages.iter().zip(faces) {
            let id = message.id.clone();
            let open = Action::OpenMessage(room.account, room.channel.clone(), id);
            let author = own.lists.called(&message.author);
            let key = message.id.as_str();
            let row = list.tap(key, author, brief(own, message), open, "Open");
            row.at = Some(message.at);
            row.face = face.map(Face::of_author);
        }
        if pinned.is_some_and(|pinned| pinned.next.is_some()) {
            let more = Action::MorePins(room.account, room.channel.clone());
            list.tap("more", "Show more", "", more, "Show");
        }
        let own = if is_gone {
            Some(GONE)
        } else if !pinned.is_some_and(|pinned| pinned.is_loaded) {
            Some("Loading…")
        } else if messages.is_empty() {
            Some("Nothing is pinned here yet. A long press on a message offers it.")
        } else {
            None
        };
        Some(View {
            shape: Shape {
                title: "Pinned messages".into(),
                goes_back: true,
                is_list: true,
                ..Shape::default()
            },
            status: notice.or(own.map(str::to_owned)),
            busy: false,
            rows: list.rows,
        })
    }
}
