//! Limits how long cached content stays readable without the server.
use crate::{
    Error, Result,
    codec::{Reader, Writer},
};
use std::{cell::Cell, time::Duration};

/// Clock corrections up to this size are normal.
const SKEW_MS: u64 = 5 * 60 * 1000;
/// How far the saved clock may fall behind the running one.
const SAVE_EVERY_MS: u64 = 15 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseState {
    Active { remaining: Duration },
    Expired,
}

#[derive(Default)]
pub(crate) struct Lease {
    authorized: u64,
    /// The latest wall time seen, so that turning the clock back gains nothing.
    seen: Cell<u64>,
    lapsed: Cell<bool>,
    saved: Option<(u64, u64, bool)>,
}

impl Lease {
    pub fn renew(&mut self, now: u64) {
        self.authorized = now;
        self.seen.set(now);
        self.lapsed.set(false);
        self.saved = None;
    }

    pub fn check(&self, now: u64, limit: Duration) -> Result<Duration> {
        let limit = u64::try_from(limit.as_millis()).unwrap_or(u64::MAX);
        let used = now.max(self.seen.get()).saturating_sub(self.authorized);
        if now.saturating_add(SKEW_MS) < self.seen.get() || used >= limit {
            self.lapsed.set(true);
        }
        self.seen.set(self.seen.get().max(now));
        if self.lapsed.get() {
            return Err(Error::LeaseExpired);
        }
        Ok(Duration::from_millis(limit - used))
    }

    /// The record to store, if the stored one is missing or out of date.
    pub fn unsaved(&self) -> Option<Vec<u8>> {
        let current = (self.authorized, self.seen.get(), self.lapsed.get());
        let fresh = self.saved.is_some_and(|(authorized, seen, lapsed)| {
            authorized == current.0
                && lapsed == current.2
                && current.1.saturating_sub(seen) < SAVE_EVERY_MS
        });
        if fresh {
            return None;
        }
        let mut out = Writer::default();
        out.u64(current.0);
        out.u64(current.1);
        out.u8(u8::from(current.2));
        Some(out.finish())
    }

    pub fn saved(&mut self) {
        self.saved = Some((self.authorized, self.seen.get(), self.lapsed.get()));
    }

    pub fn load(record: &[u8]) -> Result<Self> {
        let mut input = Reader::new(record);
        let (authorized, seen, lapsed) = (input.u64()?, input.u64()?, input.u8()? != 0);
        input.end()?;
        Ok(Self {
            authorized,
            seen: Cell::new(seen),
            lapsed: Cell::new(lapsed),
            saved: Some((authorized, seen, lapsed)),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 24 * 60 * 60 * 1000;
    const LIMIT: Duration = Duration::from_secs(14 * 24 * 60 * 60);

    #[test]
    fn expires_at_the_limit_and_stays_expired_until_renewed() {
        let mut lease = Lease::default();
        lease.renew(100 * DAY);
        assert_eq!(
            lease.check(113 * DAY, LIMIT),
            Ok(Duration::from_millis(DAY))
        );
        assert!(lease.check(114 * DAY, LIMIT).is_err());
        assert!(lease.check(114 * DAY - 1, LIMIT).is_err());
        lease.renew(114 * DAY);
        assert_eq!(lease.check(114 * DAY, LIMIT), Ok(LIMIT));
    }

    #[test]
    fn turning_the_clock_back_expires_the_lease_across_a_restart() -> Result<()> {
        let mut lease = Lease::default();
        lease.renew(100 * DAY);
        lease.check(110 * DAY, LIMIT)?;
        assert!(lease.check(110 * DAY - SKEW_MS, LIMIT).is_ok());
        let restored = Lease::load(&lease.unsaved().unwrap())?;
        assert!(restored.check(109 * DAY, LIMIT).is_err());
        // The refusal survives another restart with a corrected clock.
        let restored = Lease::load(&restored.unsaved().unwrap())?;
        assert!(restored.check(110 * DAY, LIMIT).is_err());
        Ok(())
    }

    #[test]
    fn records_are_rewritten_only_when_they_fall_behind() -> Result<()> {
        let mut lease = Lease::default();
        lease.renew(DAY);
        assert!(lease.unsaved().is_some());
        lease.saved();
        lease.check(DAY + SAVE_EVERY_MS - 1, LIMIT)?;
        assert!(lease.unsaved().is_none());
        lease.check(DAY + SAVE_EVERY_MS, LIMIT)?;
        assert!(lease.unsaved().is_some());
        Ok(())
    }
}
