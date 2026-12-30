//! What waits for the reader, in numbers and in words.
use crate::ById;
use aulora_api::{
    Id,
    chat::{MAX_COUNT, Unread},
};

/// The server allows 256 streams on one connection, and open channels need some too.
pub const FOLLOWED: usize = 180;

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

/// The channels whose counts come in a stream of their own, each with the event to go on from. The
/// others are asked for now and then, so a mention there is heard of late. Those that this person
/// is in go first, and then those where something happened last. A new channel has no messages
/// yet, but its first ones are about to come, so it counts from when it was made.
pub fn followed<'a>(
    counts: impl IntoIterator<Item = &'a Unread>,
    is_own: impl Fn(&Id) -> bool,
) -> ById<i64> {
    let counts = counts.into_iter().map(|one| {
        let id = &one.channel;
        (is_own(id), one.last_at.max(made_at(id)), id, one.cursor)
    });
    let mut counts: Vec<_> = counts.collect();
    counts.sort_unstable();
    let first = counts.into_iter().rev().take(FOLLOWED);
    first.map(|(.., id, cursor)| (id.clone(), cursor)).collect()
}

/// The server's own IDs begin with the time. One that came from 1.x doesn't say it.
fn made_at(id: &Id) -> Option<i64> {
    let id = id.as_str();
    let says_it = id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit());
    let time = id.get(..12).filter(|_| says_it)?;
    i64::from_str_radix(time, 16).ok()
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
    fn a_new_channel_has_a_stream_also_when_there_are_too_many() {
        let id = |id: String| Id::new(id).unwrap();
        let of = |channel: Id, last_at| Unread {
            channel,
            last_at,
            cursor: 7,
            ..unread(0, 0, 0)
        };
        let full = i64::try_from(FOLLOWED).unwrap();
        let mut all: Vec<Unread> = (1..=full)
            .map(|at| of(id(format!("c{at}")), Some(at)))
            .collect();
        let quiet = id("c1".into());
        let first = followed(&all, |_| true);
        assert_eq!((first.len(), first.get(&quiet)), (FOLLOWED, Some(&7)));

        // Nobody has written there yet. Its ID says that it was made after the last message.
        let new = id(format!("{:012x}{:020x}", full + 1, 9));
        all.push(of(new.clone(), None));
        let then = followed(&all, |_| true);
        assert_eq!(then.len(), FOLLOWED);
        assert!(then.contains_key(&new) && !then.contains_key(&quiet));

        // What this person is in goes first, however quiet it is.
        let then = followed(&all, |id| *id == quiet);
        assert!(then.contains_key(&quiet) && then.contains_key(&new));
        assert!(!then.contains_key(&id("c2".into())));

        // An ID from 1.x says nothing of a time.
        assert_eq!(made_at(&id("k17".repeat(10) + "ab")), None);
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
