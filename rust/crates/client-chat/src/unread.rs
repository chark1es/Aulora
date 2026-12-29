//! What waits for the reader, in numbers and in words.
use crate::ById;
use aulora_api::chat::{MAX_COUNT, Unread};

/// For the feature's own badge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Total {
    /// Mentions, and threads with one.
    pub for_you: u32,
    pub activity: bool,
}

/// Leave out what the reader has hidden.
pub fn total<'a>(counts: impl IntoIterator<Item = &'a Unread>) -> Total {
    counts.into_iter().fold(Total::default(), |sum, one| Total {
        for_you: sum.for_you + one.mentions + one.threads,
        activity: sum.activity || one.unread > 0,
    })
}

/// Which count of a channel is the newer one, however late it comes. Most say it themselves: an
/// event counts the messages up to its place, and what was read never goes back. Seeing a thread
/// changes neither, so among equal ones the last question decides.
#[derive(Debug, Default)]
pub struct Turns {
    last: u64,
    /// Which question brought the count that is here.
    taken: ById<u64>,
}

impl Turns {
    /// For what comes in a stream and answers no question. A thread that was seen since then leads
    /// to a question.
    pub const EVENT: u64 = 0;

    /// A question leaves now. The number belongs to its answer.
    pub fn ask(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    /// Whether `one` takes the place of what is `known` of the same channel.
    pub fn takes(&mut self, one: &Unread, turn: u64, known: Option<&Unread>) -> bool {
        let before = self.taken.get(&one.channel).copied().unwrap_or_default();
        let is_late = known
            .is_some_and(|known| (one.cursor, one.read, turn) < (known.cursor, known.read, before));
        if !is_late {
            self.taken.insert(one.channel.clone(), turn);
        }
        !is_late
    }
}

/// A count as shown. The server stops counting at [`MAX_COUNT`].
pub fn label(count: u32) -> String {
    if count >= MAX_COUNT {
        format!("{}+", MAX_COUNT - 1)
    } else {
        count.to_string()
    }
}

/// What a screen reader says after the channel's name.
pub fn describe(counts: &Unread) -> Option<String> {
    let some = |count: u32, one: &str, many: &str| {
        (count > 0).then(|| {
            let what = if count == 1 { one } else { many };
            format!("{} {what}", label(count))
        })
    };
    let parts: Vec<String> = [
        some(counts.mentions, "mention", "mentions"),
        some(counts.threads, "thread mentions you", "threads mention you"),
        some(counts.unread, "unread message", "unread messages"),
    ]
    .into_iter()
    .flatten()
    .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::Id;

    fn unread(unread: u32, mentions: u32, threads: u32) -> Unread {
        Unread {
            channel: Id::new("c").unwrap(),
            read: 0,
            unread,
            mentions,
            mass_mentions: 0,
            threads,
            last_at: None,
            last_seq: None,
            last_author: None,
            cursor: 0,
        }
    }

    #[test]
    fn a_count_that_comes_late_changes_nothing() {
        let at = |cursor, read| Unread {
            read,
            cursor,
            ..unread(1, 0, 0)
        };
        let mut turns = Turns::default();
        let (first, second) = (turns.ask(), turns.ask());
        assert!(turns.takes(&at(5, 0), Turns::EVENT, None));
        assert!(!turns.takes(&at(4, 9), first, Some(&at(5, 0))));
        assert!(turns.takes(&at(5, 4), second, Some(&at(5, 0))));
        assert!(!turns.takes(&at(5, 0), second, Some(&at(5, 4))));
        // A thread was seen elsewhere between the two questions. Nothing else tells them apart.
        assert!(!turns.takes(&at(5, 4), first, Some(&at(5, 4))));
        assert!(!turns.takes(&at(5, 4), Turns::EVENT, Some(&at(5, 4))));
        let third = turns.ask();
        assert!(turns.takes(&at(5, 4), third, Some(&at(5, 4))));
        assert!(turns.takes(&at(6, 4), Turns::EVENT, Some(&at(5, 4))));
    }

    #[test]
    fn mentions_are_counted_and_the_rest_is_a_dot() {
        let sum = |counts: &[Unread]| {
            let sum = total(counts);
            (sum.for_you, sum.activity)
        };
        assert_eq!(sum(&[]), (0, false));
        assert_eq!(sum(&[unread(3, 0, 0), unread(0, 0, 0)]), (0, true));
        assert_eq!(sum(&[unread(3, 2, 1), unread(0, 0, 4)]), (7, true));
    }

    #[test]
    fn a_partial_count_says_so() {
        assert_eq!((label(99), label(100)), ("99".into(), "99+".into()));
        assert_eq!(describe(&unread(0, 0, 0)), None);
        assert_eq!(
            describe(&unread(100, 1, 0)).unwrap(),
            "1 mention, 99+ unread messages"
        );
    }
}
