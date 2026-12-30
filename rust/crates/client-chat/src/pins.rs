//! The pinned messages of a channel, while someone looks at them. Pages of them and what
//! happens to a message come in any order.
use aulora_api::{
    access::{Cursor, Page},
    chat::Message,
};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pinned {
    /// The newest pin first.
    pub messages: Vec<Message>,
    /// For the next page, if there is one.
    pub next: Option<Cursor>,
    pub is_loaded: bool,
    /// Events since the question for a page, which can be newer than that.
    late: Option<Vec<Message>>,
}

impl Pinned {
    /// Call before asking for a page. Only the last question counts.
    pub fn asked(&mut self) {
        self.late = Some(vec![]);
    }

    /// The page didn't come.
    pub fn gave_up(&mut self) {
        self.late = None;
    }

    /// Takes the page that was asked for last: the first one, or the one from `next` on.
    pub fn add(&mut self, page: Page<Message>, is_first: bool) {
        if is_first {
            self.messages.clear();
        }
        for one in page.items {
            // One that was pinned again meanwhile is further up.
            if self.messages.iter().all(|other| other.id != one.id) {
                self.messages.push(one);
            }
        }
        self.next = page.next;
        self.is_loaded = true;
        for message in self.late.take().into_iter().flatten() {
            self.receive(&message);
        }
    }

    /// Takes a new or changed message of the channel, from an event. True if the list is
    /// different now.
    pub fn receive(&mut self, message: &Message) -> bool {
        if let Some(late) = &mut self.late {
            late.push(message.clone());
        }
        if !self.is_loaded {
            return false;
        }
        let list = &mut self.messages;
        let at = list.iter().position(|one| one.id == message.id);
        match (at, message.pinned_at) {
            (Some(at), Some(_)) if list[at] == *message => false,
            (Some(at), Some(_)) => {
                list[at].clone_from(message);
                list.sort_by_key(|one| std::cmp::Reverse(one.pinned_at));
                true
            }
            (Some(at), None) => {
                list.remove(at);
                true
            }
            (None, Some(_)) => {
                list.push(message.clone());
                list.sort_by_key(|one| std::cmp::Reverse(one.pinned_at));
                // An older one belongs on a page that isn't loaded yet.
                let is_last = list.last().is_some_and(|last| last.id == message.id);
                if is_last && self.next.is_some() {
                    list.pop();
                    return false;
                }
                true
            }
            (None, None) => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::track::tests::message;

    fn pinned(seq: i64, at: i64) -> Message {
        Message {
            pinned_at: Some(at),
            ..message(seq, "mira", "a")
        }
    }
    fn page(items: Vec<Message>, more: bool) -> Page<Message> {
        let next = more.then(|| Cursor {
            at: 10,
            id: "m1".into(),
        });
        Page { items, next }
    }
    fn seqs(pins: &Pinned) -> Vec<i64> {
        pins.messages.iter().map(|one| one.seq).collect()
    }

    #[test]
    fn a_late_page_doesnt_undo_what_happened_meanwhile() {
        let mut pins = Pinned::default();
        pins.asked();
        assert!(!pins.receive(&message(3, "mira", "a")));
        assert!(!pins.receive(&pinned(4, 40)));
        // The server read it before both.
        pins.add(page(vec![pinned(3, 30), pinned(2, 20)], true), true);
        assert_eq!(seqs(&pins), [4, 2]);
        // Older than all that are here, and there are more.
        assert!(!pins.receive(&pinned(1, 10)));
        assert!(!pins.receive(&pinned(2, 20)) && !pins.receive(&message(9, "mira", "a")));
        // The next page still has one that is pinned again by now.
        pins.asked();
        assert!(pins.receive(&pinned(1, 50)));
        pins.add(page(vec![pinned(1, 10), pinned(5, 5)], false), false);
        assert_eq!(seqs(&pins), [1, 4, 2, 5]);
        assert!(pins.receive(&message(2, "mira", "a")));
        assert_eq!(seqs(&pins), [1, 4, 5]);
    }
}
