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

/// Whether `one` is older than what is `known` of the same channel, and has only come late.
/// Reading elsewhere changes the mark without an event, and it never goes back.
pub fn is_late(one: &Unread, known: &Unread) -> bool {
    (one.cursor, one.read) < (known.cursor, known.read)
}

/// Takes what the server has counted, unless something newer is here. An answer can come after
/// an event that has happened since.
pub fn keep(all: &mut ById<Unread>, one: Unread) {
    let known = all.get(&one.channel);
    if known.is_none_or(|known| !is_late(&one, known)) {
        all.insert(one.channel.clone(), one);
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
    fn a_count_that_comes_late_is_known_as_such() {
        let at = |cursor, read| Unread {
            read,
            cursor,
            ..unread(1, 0, 0)
        };
        assert!(is_late(&at(4, 9), &at(5, 0)));
        assert!(is_late(&at(5, 0), &at(5, 4)));
        // Something else changes without either, such as a mention in a thread that was seen.
        assert!(!is_late(&at(5, 4), &at(5, 4)));
        assert!(!is_late(&at(6, 0), &at(5, 4)));
        let mut all = ById::new();
        for one in [at(5, 0), at(4, 9), at(5, 4), at(5, 0)] {
            keep(&mut all, one);
        }
        assert!(all.values().eq([&at(5, 4)]));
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
