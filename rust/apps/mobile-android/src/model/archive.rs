//! A long synthetic history to load the timeline with. It sits in front of the
//! first conversation's own messages, and hands out older ones a page at a time.

use aulora_chat::{Conversation, Message};

/// How many older messages arrive at once.
pub const PAGE: usize = 100;
/// The pages still to load when the conversation opens.
const PAGES_LEFT: usize = 5;
/// The most that a launch can ask for.
const MOST: usize = 20_000;

/// Sentences of different lengths and scripts, so that rows differ in height.
const TEXT: [&str; 7] = [
    "Yes.",
    "The new contour map is up. Can you check the northern loop before lunch?",
    "明日の打ち合わせは十時からです。地図も持ってきてください。",
    "سأرسل الخريطة الجديدة بعد الظهر 🗺️",
    "👩🏽‍💻🎉",
    "I walked the whole route this morning. The switchbacks are hard to read on a small screen, the river crossing is missing, and the parking area moved to the other side of the road.\nEverything else matches.",
    "Two lines:\none more thing to pack.",
];

#[derive(Default)]
pub struct Archive {
    /// Newest first, so that an older page goes at the end.
    messages: Vec<Message>,
    total: usize,
}

impl Archive {
    /// `size` messages now, and a few pages more on request.
    pub fn new(conversation: &Conversation, size: usize) -> Self {
        let size = size.min(MOST);
        let mut archive = Self::default();
        if size > 0 {
            archive.total = size + PAGE * PAGES_LEFT;
            archive.extend(conversation, size);
        }
        archive
    }

    fn extend(&mut self, conversation: &Conversation, count: usize) {
        let authors = conversation.sample_messages();
        let start = self.messages.len();
        let end = (start + count).min(self.total);
        self.messages.extend((start..end).map(|age| Message {
            author: authors[age % authors.len()].0,
            body: format!("#{} {}", age + 1, TEXT[age % TEXT.len()]),
        }));
    }

    /// Adds a page before the oldest message, and returns how many that was.
    pub fn load_older(&mut self, conversation: &Conversation) -> usize {
        let before = self.messages.len();
        self.extend(conversation, PAGE);
        self.messages.len() - before
    }

    pub fn has_older(&self) -> bool {
        self.messages.len() < self.total
    }

    pub fn len(&self) -> usize {
        self.messages.len()
    }

    /// By age: 0 is the newest.
    pub fn get(&self, age: usize) -> Option<&Message> {
        self.messages.get(age)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_pages_never_change_what_was_loaded() {
        let mut archive = Archive::new(&aulora_chat::DESIGN, 250);
        assert_eq!(archive.len(), 250);
        let newest = archive.get(0).cloned();
        let oldest = archive.get(249).cloned();
        for _ in 0..PAGES_LEFT {
            assert!(archive.has_older());
            assert_eq!(archive.load_older(&aulora_chat::DESIGN), PAGE);
        }
        assert!(!archive.has_older());
        assert_eq!(archive.load_older(&aulora_chat::DESIGN), 0);
        assert_eq!(archive.get(0).cloned(), newest);
        assert_eq!(archive.get(249).cloned(), oldest);
        assert!(archive.get(250).unwrap().body.starts_with("#251 "));
    }

    #[test]
    fn an_ordinary_launch_has_no_archive_and_a_huge_one_is_capped() {
        let none = Archive::new(&aulora_chat::DESIGN, 0);
        assert!(none.len() == 0 && !none.has_older());
        assert_eq!(Archive::new(&aulora_chat::DESIGN, usize::MAX).len(), MOST);
    }
}
