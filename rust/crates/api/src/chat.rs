//! Messages, threads, reactions, pins and what someone has read.
//!
//! **Streams.** `chat:<channel>` carries the content of one channel or
//! conversation, and `activity:<channel>` only its counts, for a list of
//! channels. Both close at once when the reader loses access. `user:<id>` gets
//! `read` ([`ReadMark`]) when that account has read a channel on any device, and
//! `threads` when it has seen or followed threads. Ask for the counts again then.
//!
//! **Search** happens on the device. [`Archive`] fills its index, the streams
//! keep it current, and [`MessagesById`] proves before a result is shown that
//! the reader may still see it.
use crate::{Command, Id, Query, access::Cursor, access::Page};
use serde::{Deserialize, Serialize};

/// In UTF-16 units, as in 1.x.
pub const MAX_BODY: usize = 4000;
pub const MAX_ATTACHMENTS: usize = 10;
/// Counts in [`Unread`] stop here. Show it as "99+".
pub const MAX_COUNT: u32 = 100;
/// Channels in one [`UnreadCounts`], and messages in one [`MessagesById`].
pub const MAX_CHANNELS: usize = 200;
pub const MAX_MESSAGES: usize = 100;
/// How long someone counts as typing after a signal. Send the next one earlier.
pub const TYPING_MS: i64 = 8_000;

/// Whom and what a message names. The server drops what the author can't see
/// and what they may not mention.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Mentions {
    pub users: Vec<Id>,
    pub roles: Vec<Id>,
    pub channels: Vec<Id>,
    pub categories: Vec<Id>,
    /// Counts only if the text really has `@everyone` outside of code, quotes
    /// and links. The same goes for `here`.
    pub everyone: bool,
    pub here: bool,
}

/// A line that the server wrote about something that happened, such as a pin.
/// The author of the message is who did it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct System {
    /// `pin`, or a name that another feature brings: `bot.token`, `bot.code` and `bot.rights`
    /// when a bot leaves a conversation.
    pub kind: String,
    /// What it speaks of. For `pin`, the pinned message, and for the others the bot.
    pub target: Option<Id>,
}

/// The message that another one replies to, as it is when it's read. When that
/// message changes, only its own event comes, so update the quotes of it too.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Quote {
    pub id: Id,
    pub author: Id,
    /// The beginning of the text. `None` once it is deleted.
    pub excerpt: Option<String>,
}

impl Quote {
    /// How many characters of the text are in one.
    pub const EXCERPT: usize = 200;
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reaction {
    pub emoji: String,
    pub count: u32,
    /// Whether the reader is among them.
    pub mine: bool,
    /// The first few. [`Reactors`] has everyone.
    pub users: Vec<Id>,
}

/// The replies to a message.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Replies {
    pub count: u32,
    pub last_at: i64,
    /// Who replied last, newest first, at most four.
    pub people: Vec<Id>,
}

/// A message as one reader sees it. It replaces every older copy.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: Id,
    pub channel: Id,
    /// Its place in the channel. Sort by this and not by time.
    pub seq: i64,
    pub author: Id,
    pub at: i64,
    /// `None` once it is deleted, or if the server can't open it any more.
    pub body: Option<String>,
    /// The first message of the thread that this one is in.
    pub thread: Option<Id>,
    pub reply_to: Option<Quote>,
    /// In the author's order.
    pub attachments: Vec<Id>,
    /// `users` has the first hundred people named one by one.
    pub mentions: Mentions,
    /// Named directly or through a role, and not by `@everyone`.
    pub mentions_me: bool,
    pub reactions: Vec<Reaction>,
    pub replies: Option<Replies>,
    pub edited_at: Option<i64>,
    /// Show nothing of it, and drop it from caches and search.
    pub deleted_at: Option<i64>,
    pub pinned_at: Option<i64>,
    pub system: Option<System>,
}

impl Message {
    /// Which text this is, for [`Correct::seen`]. Each edit has a higher one, and zero is the text
    /// that was sent.
    pub fn revision(&self) -> i64 {
        self.edited_at.unwrap_or(0)
    }
}

/// Neighbouring messages, oldest first. Deleted ones are among them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    pub messages: Vec<Message>,
    /// Whether there are more before the first or after the last one.
    pub older: bool,
    pub newer: bool,
}

/// The snapshot of `chat:<channel>`. Its event `message` has a [`Message`],
/// new or changed, of the channel or of one of its threads. Other features may
/// add kinds of their own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelSnapshot {
    /// The newest messages outside of threads.
    pub window: Window,
    /// Up to where the reader has read.
    pub read: i64,
}

/// The signal `typing` that a client sends on `chat:<channel>`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Typing {
    /// False when they stopped.
    pub typing: bool,
    #[serde(default)]
    pub thread: Option<Id>,
}

/// What the others receive.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Typist {
    pub user: Id,
    pub thread: Option<Id>,
    /// Not typing any more once this has passed.
    pub until: i64,
}

/// What someone hasn't read in one channel: the snapshot of
/// `activity:<channel>` and the data of its event `activity`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Unread {
    pub channel: Id,
    /// Up to where the reader has read. Zero if they never did.
    pub read: i64,
    /// Messages of others outside of threads, up to [`MAX_COUNT`].
    pub unread: u32,
    /// Those of them that name the reader, up to [`MAX_COUNT`].
    pub mentions: u32,
    /// The part of `mentions` that only `@everyone` or `@here` made.
    pub mass_mentions: u32,
    /// Threads here with a mention that the reader hasn't seen.
    pub threads: u32,
    pub last_at: Option<i64>,
    /// The place of that message. Two can have the same time.
    pub last_seq: Option<i64>,
    pub last_author: Option<Id>,
    /// Subscribe to `activity:<channel>` with this cursor to miss nothing.
    pub cursor: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadMark {
    pub id: Id,
    pub seq: i64,
}

/// Where a window starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "seq", rename_all = "camelCase")]
pub enum Anchor {
    Oldest,
    Newest,
    Before(i64),
    After(i64),
    /// Half of the messages from before, and the other half from there on.
    Around(i64),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadView {
    pub root: Message,
    pub replies: Window,
    /// Whether the thread is in the reader's list of threads. Replies that name nobody are
    /// announced only then, or if the reader chose
    /// [`Level::All`](crate::notifications::Level::All) for this channel.
    pub following: bool,
}

/// A message, wherever it is, with what surrounds it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Located {
    pub message: Message,
    /// The thread's first message, if this is a reply.
    pub root: Option<Message>,
    /// The channel around the message or the thread's first message.
    pub window: Window,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Followed {
    pub root: Message,
    /// Whether someone named the reader and they haven't seen it.
    pub mentioned: bool,
    /// Whether the reader has replied.
    pub replied: bool,
}

/// The last row of a page of threads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadCursor {
    pub mentioned: bool,
    pub last: Cursor,
}

/// Threads with an unseen mention first, then by their last reply.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadPage {
    pub items: Vec<Followed>,
    pub next: Option<ThreadCursor>,
}

/// How far the stream `chat:<channel>` is. Everything in a channel that a search can find or lose
/// moves it: a message, a reply, an edit and a deletion.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Head {
    pub channel: Id,
    pub head: i64,
}

/// Replies in threads that the caller has nothing to do with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LooseReplies {
    /// Oldest first, by others.
    pub messages: Vec<Message>,
    /// Ask again from here.
    pub seq: i64,
}

/// Newest first, with the replies of threads and with deleted messages.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchivePage {
    pub messages: Vec<Message>,
    /// Ask again from here. `None` at the beginning of the channel.
    pub before: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sent {
    pub id: Id,
    pub seq: i64,
    pub at: i64,
}

macro_rules! requests {
    ($kind:ident: $($(#[$note:meta])* $name:ident($wire:literal) -> $output:ty {
        $($(#[$field_note:meta])* $field:ident: $type:ty,)*
    })*) => {$(
        $(#[$note])*
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        pub struct $name {
            $($(#[$field_note])* pub $field: $type,)*
        }
        impl $kind for $name {
            const NAME: &'static str = $wire;
            type Output = $output;
        }
    )*};
}

/// [`Correct`] without a look at what the message says by then, for a program that alone writes its
/// own messages, such as a bot. A person who changes what they read sends the other one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Edit {
    pub message: Id,
    pub body: String,
}

impl Command for Edit {
    const NAME: &'static str = Correct::NAME;
    type Output = ();
}

requests! { Command:
    /// To post a reply to the channel too, send the text a second time without
    /// `thread`.
    SendMessage("chat.send") -> Sent {
        channel: Id,
        body: String,
        /// The first message of a thread to reply in.
        #[serde(default)]
        thread: Option<Id>,
        /// A message of the same channel to quote.
        #[serde(default)]
        reply_to: Option<Id>,
        #[serde(default)]
        attachments: Vec<Id>,
        #[serde(default)]
        mentions: Mentions,
    }
    /// Changes the text and nothing else. Nobody is notified again. It is a conflict if the message
    /// has another text by then than the one that was changed. Show both, and ask.
    Correct("chat.edit") -> () {
        message: Id,
        body: String,
        /// The [`Message::revision`] that the person saw. Without it the text goes over any other.
        #[serde(default)]
        seen: Option<i64>,
    }
    /// Removes the text, the files and the reactions for good.
    Delete("chat.delete") -> () {
        message: Id,
    }
    Pin("chat.pin") -> () {
        message: Id,
        pinned: bool,
    }
    /// Adds or removes the caller's own reaction. Repeating it changes nothing.
    React("chat.react") -> () {
        message: Id,
        emoji: String,
        on: bool,
    }
    /// Moves the caller's mark forward to a [`Message::seq`], and never back.
    MarkRead("chat.mark_read") -> () {
        channel: Id,
        seq: i64,
    }
    /// The caller has seen every mention in threads that had their last reply
    /// by then. Use the newest [`Replies::last_at`] that was on the screen.
    SeeThreads("chat.see_threads") -> () {
        until: i64,
    }
    /// The same for one thread, up to a [`Message::seq`].
    SeeThread("chat.see_thread") -> () {
        thread: Id,
        seq: i64,
    }
    /// Replying and being named follow a thread by themselves. Whoever follows one hears of its
    /// replies, also without having joined the channel.
    FollowThread("chat.follow_thread") -> () {
        thread: Id,
        following: bool,
    }
}

requests! { Query:
    /// The messages of a channel outside of threads.
    History("chat.history") -> Window {
        channel: Id,
        from: Anchor,
        /// By default and at most a hundred.
        #[serde(default)]
        limit: Option<u32>,
    }
    GetThread("chat.thread") -> ThreadView {
        thread: Id,
        from: Anchor,
        #[serde(default)]
        limit: Option<u32>,
    }
    /// For a link, a pin or a search result.
    Locate("chat.locate") -> Located {
        message: Id,
    }
    /// The ones that the caller may read now. The others are left out.
    MessagesById("chat.messages") -> Vec<Message> {
        messages: Vec<Id>,
    }
    /// Everything in a channel, for the search index of a device.
    Archive("chat.archive") -> ArchivePage {
        channel: Id,
        #[serde(default)]
        before: Option<i64>,
    }
    /// Of every channel that the caller can read. Whoever keeps an index sees here which
    /// channels have something new for it.
    Heads("chat.heads") -> Vec<Head> {}
    /// The newest pin first.
    Pins("chat.pins") -> Page<Message> {
        channel: Id,
        #[serde(default)]
        before: Option<Cursor>,
    }
    /// Who reacted with an emoji, first to last.
    Reactors("chat.reactors") -> Page<Id> {
        message: Id,
        emoji: String,
        #[serde(default)]
        after: Option<Cursor>,
    }
    /// Channels that the caller can't read are left out.
    UnreadCounts("chat.unread") -> Vec<Unread> {
        channels: Vec<Id>,
    }
    /// The threads that the caller follows.
    Threads("chat.threads") -> ThreadPage {
        #[serde(default)]
        before: Option<ThreadCursor>,
    }
    /// What is new in the threads of a channel that the caller neither follows nor left. It is
    /// for whoever chose [`Level::All`](crate::notifications::Level::All) for this channel, and
    /// has the newest fifty of the last thousand messages. Without `after` it only says where
    /// to begin.
    GetLooseReplies("chat.loose_replies") -> LooseReplies {
        channel: Id,
        #[serde(default)]
        after: Option<i64>,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_plain_message_needs_only_a_channel_and_a_body() {
        let send: SendMessage =
            serde_json::from_value(json!({"channel": "c", "body": "hi"})).unwrap();
        assert_eq!(send.mentions, Mentions::default());
        assert!(send.thread.is_none() && send.attachments.is_empty());
        // A client can't write as someone else or as the server.
        for extra in ["author", "system", "seq"] {
            let forged = json!({"channel": "c", "body": "hi", extra: "x"});
            assert!(
                serde_json::from_value::<SendMessage>(forged).is_err(),
                "{extra}"
            );
        }
    }

    #[test]
    fn a_window_can_start_anywhere() {
        for (from, wire) in [
            (Anchor::Newest, json!({"type": "newest"})),
            (Anchor::Around(7), json!({"type": "around", "seq": 7})),
        ] {
            assert_eq!(serde_json::to_value(from).unwrap(), wire);
            assert_eq!(serde_json::from_value::<Anchor>(wire).unwrap(), from);
        }
    }
}
