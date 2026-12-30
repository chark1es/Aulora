/// Before the first time. Each one is twice as long, up to a bit more than five minutes.
const FIRST: u64 = 5_000;
const LONGEST: u32 = 6;

/// When to ask again for a stream that the server has ended with [`News::Closed`]. It ends one
/// for good, and says nothing when access is back. So whoever still shows it asks for a snapshot
/// once something says that it is there again, such as a list, and by itself with longer and
/// longer pauses: the end can also come after that.
///
/// Until the snapshot is here, it stays closed. Times are the caller's own, in milliseconds.
///
/// [`News::Closed`]: crate::News::Closed
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Again {
    at: Option<u64>,
    times: u32,
    asked: bool,
}

impl Again {
    /// The server has ended it, or refused it once more.
    pub fn ended(&mut self, now: u64) {
        self.asked = false;
        self.at = Some(now + (FIRST << self.times));
        self.times = (self.times + 1).min(LONGEST);
    }

    /// It is asked for now. Then the next snapshot counts.
    pub fn asks(&mut self) {
        (self.at, self.asked) = (None, true);
    }

    pub fn is_asked(&self) -> bool {
        self.asked
    }

    pub fn wake(&self) -> Option<u64> {
        self.at
    }

    /// Whether the pause is over. Only once for each.
    pub fn is_due(&mut self, now: u64) -> bool {
        self.at.take_if(|at| *at <= now).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pauses_grow_and_only_a_question_makes_a_snapshot_count() {
        let mut again = Again::default();
        assert!(!again.is_due(u64::MAX) && !again.is_asked());
        let mut now = 0;
        for pause in [5, 10, 20, 40, 80, 160, 320, 320] {
            again.ended(now);
            now += pause * 1000;
            assert_eq!(again.wake(), Some(now));
            assert!(!again.is_due(now - 1) && again.is_due(now) && !again.is_due(now));
            again.asks();
            assert!(again.is_asked() && again.wake().is_none());
        }
        again.ended(now);
        assert!(!again.is_asked());
    }
}
