//! Neighbouring messages of a channel or a thread, as a client shows them.
use aulora_api::{
    Id,
    chat::{Message, Quote, Window},
};
use std::collections::VecDeque;

/// The server's length of a quote, in characters.
const EXCERPT: usize = 200;
/// Messages of one author within this time read as one block.
const TOGETHER_MS: i64 = 5 * 60 * 1000;

/// What an event changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changed {
    /// A new message stands at the end.
    pub appended: bool,
    /// The positions of messages that look different now.
    pub messages: Vec<usize>,
}

/// Every message between its first and its last one, oldest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    /// The first message of the thread that this shows. `None` for a channel.
    thread: Option<Id>,
    messages: VecDeque<Message>,
    pub older: bool,
    /// Whether newer ones are missing here. Then new messages aren't added.
    pub newer: bool,
    /// Events about messages that aren't here, while a page is on its way.
    late: Option<Vec<Message>>,
}

impl Track {
    pub fn new(thread: Option<Id>, window: Window) -> Self {
        let mut track = Self {
            thread,
            older: window.older,
            newer: window.newer,
            ..Self::default()
        };
        track.add(window.messages, true);
        track
    }

    pub fn messages(&self) -> &VecDeque<Message> {
        &self.messages
    }

    pub fn first(&self) -> Option<&Message> {
        self.messages.front()
    }

    pub fn last(&self) -> Option<&Message> {
        self.messages.back()
    }

    pub fn position(&self, message: &Id) -> Option<usize> {
        self.messages.iter().position(|m| m.id == *message)
    }

    fn place(&self, seq: i64) -> Result<usize, usize> {
        self.messages.binary_search_by_key(&seq, |m| m.seq)
    }

    /// Takes a new or changed message of the channel, from an event. It may
    /// belong to another thread: its quotes here change all the same.
    pub fn receive(&mut self, message: &Message) -> Changed {
        let mut changed = Changed::default();
        if let Some(late) = &mut self.late {
            late.retain(|m| m.id != message.id);
            late.push(message.clone());
        }
        if message.thread == self.thread {
            match self.place(message.seq) {
                Ok(at) => {
                    if self.messages[at] != *message {
                        self.messages[at] = message.clone();
                        changed.messages.push(at);
                    }
                }
                Err(at) if at == self.messages.len() && !self.newer => {
                    // The first one, or the next after the last.
                    self.messages.push_back(message.clone());
                    changed.appended = true;
                }
                Err(_) => {}
            }
        }
        for (at, other) in self.messages.iter_mut().enumerate() {
            if requote(other, message) {
                changed.messages.push(at);
            }
        }
        changed
    }

    /// Call before asking for a page. Events that come before the page does
    /// can be newer than what is in it.
    pub fn asked(&mut self) {
        self.late.get_or_insert_default();
    }

    /// The page didn't come.
    pub fn gave_up(&mut self) {
        self.late = None;
    }

    /// Joins the page before the first message, and returns how many it added.
    pub fn add_older(&mut self, page: Window) -> usize {
        let first = self.first().map_or(i64::MAX, |m| m.seq);
        self.older = page.older;
        let messages = page.messages.into_iter().filter(|m| m.seq < first);
        self.add(messages.collect(), false)
    }

    /// Joins the page after the last message, and returns how many it added.
    pub fn add_newer(&mut self, page: Window) -> usize {
        let last = self.last().map_or(i64::MIN, |m| m.seq);
        self.newer = page.newer;
        let messages = page.messages.into_iter().filter(|m| m.seq > last);
        let mut added = self.add(messages.collect(), true);
        added += self.arrived();
        added
    }

    fn add(&mut self, mut messages: Vec<Message>, after: bool) -> usize {
        messages.sort_by_key(|m| m.seq);
        messages.dedup_by_key(|m| m.seq);
        for message in &mut messages {
            for late in self.late.iter().flatten() {
                if late.id == message.id {
                    message.clone_from(late);
                }
                requote(message, late);
            }
        }
        let count = messages.len();
        if after {
            self.messages.extend(messages);
        } else {
            for message in messages.into_iter().rev() {
                self.messages.push_front(message);
            }
            self.late = None;
        }
        count
    }

    /// What was sent while the last page was on its way, once that page
    /// reaches the end.
    fn arrived(&mut self) -> usize {
        let mut late = self.late.take().unwrap_or_default();
        if self.newer {
            return 0;
        }
        let last = self.last().map_or(i64::MIN, |m| m.seq);
        late.retain(|m| m.thread == self.thread && m.seq > last);
        late.sort_by_key(|m| m.seq);
        let count = late.len();
        self.messages.extend(late);
        count
    }

    /// Where the unread messages begin. Someone's own words and the server's
    /// lines are never unread.
    pub fn first_unread(&self, read: i64, reader: &Id) -> Option<usize> {
        self.messages.iter().position(|m| {
            m.seq > read && m.author != *reader && m.deleted_at.is_none() && m.system.is_none()
        })
    }
}

/// Brings a quote in line with the message that it quotes. Only that message
/// has an event of its own.
fn requote(message: &mut Message, quoted: &Message) -> bool {
    let Some(quote) = message.reply_to.as_mut().filter(|q| q.id == quoted.id) else {
        return false;
    };
    let now = quote_of(quoted);
    let changed = *quote != now;
    *quote = now;
    changed
}

/// The quote that the server would make of a message.
pub fn quote_of(message: &Message) -> Quote {
    let text = message
        .body
        .as_ref()
        .filter(|_| message.deleted_at.is_none());
    Quote {
        id: message.id.clone(),
        author: message.author.clone(),
        excerpt: text.map(|text| text.chars().take(EXCERPT).collect()),
    }
}

/// Whether `next` can stand under the name that is already over `message`.
/// Compare the days too, in the reader's time zone.
pub fn together(message: &Message, next: &Message) -> bool {
    message.author == next.author
        && message.system.is_none()
        && next.system.is_none()
        && next.reply_to.is_none()
        && message.deleted_at.is_none()
        && (0..TOGETHER_MS).contains(&(next.at - message.at))
}

/// What a device may look for later. `None` takes the message out of the index.
pub fn searchable(message: &Message) -> Option<&str> {
    let shown = message.deleted_at.is_none() && message.system.is_none();
    message
        .body
        .as_deref()
        .filter(|body| shown && !body.is_empty())
}

/// Whether the text of `one` is at least as new as that of `other`, of the same message. An
/// answer and a stream can overtake each other.
pub fn is_newer(one: &Message, other: &Message) -> bool {
    one.deleted_at.is_some() || other.deleted_at.is_none() && one.edited_at >= other.edited_at
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use aulora_api::chat::Mentions;

    fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }
    pub(crate) fn message(seq: i64, author: &str, body: &str) -> Message {
        Message {
            id: id(&format!("m{seq}")),
            channel: id("c"),
            seq,
            author: id(author),
            at: seq * 1000,
            body: Some(body.into()),
            thread: None,
            reply_to: None,
            attachments: vec![],
            mentions: Mentions::default(),
            mentions_me: false,
            reactions: vec![],
            replies: None,
            edited_at: None,
            deleted_at: None,
            pinned_at: None,
            system: None,
        }
    }
    fn window(seqs: &[i64], older: bool, newer: bool) -> Window {
        Window {
            messages: seqs.iter().map(|seq| message(*seq, "mira", "a")).collect(),
            older,
            newer,
        }
    }
    fn seqs(track: &Track) -> Vec<i64> {
        track.messages().iter().map(|m| m.seq).collect()
    }
    fn quoting(seq: i64, quoted: &Message) -> Message {
        Message {
            reply_to: Some(quote_of(quoted)),
            ..message(seq, "theo", "yes")
        }
    }

    #[test]
    fn events_add_at_the_end_and_replace_in_place() {
        let mut track = Track::new(None, window(&[3, 5], true, false));
        assert!(track.receive(&message(8, "theo", "new")).appended);
        assert_eq!(seqs(&track), [3, 5, 8]);
        let edited = message(5, "mira", "edited");
        assert_eq!(track.receive(&edited).messages, [1]);
        // The same event again changes nothing.
        assert_eq!(track.receive(&edited), Changed::default());
        // It is older than what is loaded, or falls in between.
        for seq in [2, 4] {
            assert_eq!(track.receive(&message(seq, "x", "b")), Changed::default());
        }
        let reply = Message {
            thread: Some(id("m3")),
            ..message(9, "theo", "in the thread")
        };
        assert_eq!(track.receive(&reply), Changed::default());
        let mut thread = Track::new(Some(id("m3")), window(&[], false, false));
        assert!(thread.receive(&reply).appended);
        assert_eq!(thread.receive(&message(10, "x", "b")), Changed::default());
    }

    #[test]
    fn nothing_is_added_where_newer_ones_are_missing() {
        let mut track = Track::new(None, window(&[3], true, true));
        assert!(!track.receive(&message(9, "theo", "new")).appended);
        track.asked();
        track.receive(&message(12, "theo", "newer"));
        assert_eq!(track.add_newer(window(&[3, 6], true, true)), 1);
        track.asked();
        track.receive(&message(13, "theo", "newest"));
        // The page was read before 13 was sent, and has the end.
        assert_eq!(track.add_newer(window(&[9, 12], true, false)), 3);
        assert_eq!(seqs(&track), [3, 6, 9, 12, 13]);
        assert!(track.receive(&message(14, "x", "b")).appended);
    }

    #[test]
    fn a_page_never_undoes_a_newer_event() {
        let mut track = Track::new(None, window(&[9], true, false));
        track.asked();
        let mut deleted = message(4, "mira", "");
        (deleted.body, deleted.deleted_at) = (None, Some(1));
        track.receive(&deleted);
        let mut page = window(&[4], false, false);
        page.messages
            .push(quoting(6, &message(4, "mira", "secret")));
        assert_eq!(track.add_older(page), 2);
        assert_eq!(track.messages()[0], deleted);
        let quote = track.messages()[1].reply_to.as_ref().unwrap();
        assert_eq!(quote.excerpt, None);
        assert!(!track.older);
    }

    #[test]
    fn a_quote_follows_the_message_that_it_quotes() {
        let first = message(1, "mira", "before");
        let mut track = Track::new(None, window(&[1], false, false));
        track.receive(&quoting(2, &first));
        let edited = message(1, "mira", &"é".repeat(300));
        assert_eq!(track.receive(&edited).messages, [0, 1]);
        let quote = track.messages()[1].reply_to.clone().unwrap();
        assert_eq!(quote.excerpt.unwrap().chars().count(), EXCERPT);
    }

    #[test]
    fn overlapping_pages_join_once() {
        let mut track = Track::new(None, window(&[5, 6], true, false));
        assert_eq!(track.add_older(window(&[2, 3, 5], true, true)), 2);
        assert_eq!(seqs(&track), [2, 3, 5, 6]);
        assert!(track.older && !track.newer);
    }

    #[test]
    fn unread_begins_with_someone_elses_words() {
        let mut track = Track::new(None, window(&[1, 2], false, false));
        track.receive(&message(3, "eli", "mine"));
        track.receive(&message(4, "theo", "x"));
        assert_eq!(track.first_unread(1, &id("eli")), Some(1));
        assert_eq!(track.first_unread(2, &id("eli")), Some(3));
        assert_eq!(track.first_unread(4, &id("eli")), None);
    }

    #[test]
    fn one_name_stands_over_a_short_run() {
        let first = message(1, "mira", "a");
        assert!(together(&first, &message(2, "mira", "b")));
        assert!(!together(&first, &message(2, "theo", "b")));
        assert!(!together(&first, &message(400, "mira", "b")));
        assert!(!together(&first, &quoting(2, &first)));
    }
}
