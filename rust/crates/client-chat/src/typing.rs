//! Who is typing now, and when to tell the others.
use aulora_api::{
    Id,
    chat::{TYPING_MS, Typist},
};
use std::collections::BTreeMap;

/// Everyone who is typing in one channel and its threads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Typists(BTreeMap<Id, (Option<Id>, i64)>);

impl Typists {
    /// `now` is the server's time, here and below, because `until` is.
    pub fn received(&mut self, typist: Typist, now: i64) {
        if typist.until > now {
            // A server's clock that jumps must not keep someone typing.
            let until = typist.until.min(now + TYPING_MS);
            self.0.insert(typist.user, (typist.thread, until));
        } else {
            self.0.remove(&typist.user);
        }
    }

    /// Their message arrived, so they stopped.
    pub fn wrote(&mut self, user: &Id) {
        self.0.remove(user);
    }

    /// Those in the channel, or in one thread of it.
    pub fn now(&self, thread: Option<&Id>, now: i64) -> Vec<Id> {
        self.0
            .iter()
            .filter(|(_, (place, until))| place.as_ref() == thread && *until > now)
            .map(|(user, _)| user.clone())
            .collect()
    }

    /// When to look again.
    pub fn next_change(&self, now: i64) -> Option<i64> {
        self.0
            .values()
            .map(|(_, until)| *until)
            .filter(|u| *u > now)
            .min()
    }
}

/// One line for the names, already in the reader's words. `None` for nobody.
pub fn line(names: &[String]) -> Option<String> {
    match names {
        [] => None,
        [one] => Some(format!("{one} is typing…")),
        [one, two] => Some(format!("{one} and {two} are typing…")),
        _ => Some("Several people are typing…".into()),
    }
}

/// Decides when a composer sends its signal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Announcer(Option<i64>);

impl Announcer {
    /// Call after each change of the text, with any steady clock in
    /// milliseconds. Send a signal with the answer, if there is one.
    pub fn changed(&mut self, empty: bool, now: i64) -> Option<bool> {
        if empty {
            return self.stopped();
        }
        // Early enough that nobody sees a gap.
        if self.0.is_some_and(|last| now - last < TYPING_MS / 2) {
            return None;
        }
        self.0 = Some(now);
        Some(true)
    }

    /// The text was sent, or the composer went away.
    pub fn stopped(&mut self) -> Option<bool> {
        self.0.take().map(|_| false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }
    fn typist(user: &str, thread: Option<&str>, until: i64) -> Typist {
        Typist {
            user: id(user),
            thread: thread.map(id),
            until,
        }
    }

    #[test]
    fn typing_ends_by_itself_by_word_and_by_message() {
        let mut typists = Typists::default();
        typists.received(typist("mira", None, 8000), 0);
        typists.received(typist("theo", Some("m1"), 9000), 1000);
        typists.received(typist("eli", None, 9_999_999), 1000);
        assert_eq!(typists.now(None, 1000), [id("eli"), id("mira")]);
        assert_eq!(typists.now(Some(&id("m1")), 1000), [id("theo")]);
        assert_eq!(typists.next_change(1000), Some(8000));
        assert_eq!(typists.now(None, 8000), [id("eli")]);
        assert!(typists.now(None, 1000 + TYPING_MS).is_empty());
        typists.received(typist("theo", Some("m1"), 2000), 2000);
        typists.wrote(&id("mira"));
        assert_eq!(typists.now(None, 2000), [id("eli")]);
        assert!(typists.now(Some(&id("m1")), 2000).is_empty());
    }

    #[test]
    fn a_signal_goes_out_now_and_then() {
        let mut announcer = Announcer::default();
        assert_eq!(announcer.changed(true, 0), None);
        assert_eq!(announcer.changed(false, 0), Some(true));
        assert_eq!(announcer.changed(false, TYPING_MS / 2 - 1), None);
        assert_eq!(announcer.changed(false, TYPING_MS / 2), Some(true));
        assert_eq!(announcer.changed(true, TYPING_MS), Some(false));
        assert_eq!(announcer.stopped(), None);
    }

    #[test]
    fn few_are_named_and_many_are_not() {
        let names = |count: usize| vec!["Mira".to_owned(); count];
        assert_eq!(line(&names(0)), None);
        assert_eq!(line(&names(1)).unwrap(), "Mira is typing…");
        assert_eq!(line(&names(3)).unwrap(), "Several people are typing…");
    }
}
