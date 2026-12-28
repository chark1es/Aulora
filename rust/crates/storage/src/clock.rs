use crate::backend::NativeSend;
use std::time::Duration;
#[cfg(not(target_family = "wasm"))]
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// A browser supplies its own from `Date.now` and `performance.now`.
pub trait Clock: NativeSend {
    /// Wall time in milliseconds since 1970, for the offline lease.
    fn unix_ms(&self) -> u64;
    /// Time since an arbitrary start that never runs backwards, for retries.
    fn monotonic(&self) -> Duration;
}

#[cfg(not(target_family = "wasm"))]
pub struct SystemClock(Instant);

#[cfg(not(target_family = "wasm"))]
impl Default for SystemClock {
    fn default() -> Self {
        Self(Instant::now())
    }
}

#[cfg(not(target_family = "wasm"))]
impl Clock for SystemClock {
    fn unix_ms(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| {
                u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
            })
    }

    fn monotonic(&self) -> Duration {
        self.0.elapsed()
    }
}
