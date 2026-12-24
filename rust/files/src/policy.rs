use crate::Error;
use std::time::Duration;

/// Milliseconds since the Unix epoch. Every time rule reads this.
pub trait Clock: Send + Sync + 'static {
    fn now_ms(&self) -> i64;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, millis)
    }
}

fn millis(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

const DAY: Duration = Duration::from_secs(24 * 60 * 60);
const MIN_RETENTION: Duration = Duration::from_secs(30 * 24 * 60 * 60);

#[derive(Clone, Copy, Debug)]
pub struct Policy {
    /// `None` keeps every version.
    pub(crate) retention_ms: Option<i64>,
    pub(crate) backup_ms: i64,
    pub(crate) lease_ms: i64,
    pub(crate) max_bytes: usize,
}

impl Policy {
    pub fn new(retention: Option<Duration>, backup_retention: Duration) -> Result<Self, Error> {
        if retention.is_some_and(|r| r < MIN_RETENTION) {
            return Err(Error::Invalid("retention must be at least 30 days"));
        }
        // Zero would delete bytes a backup taken moments ago still names.
        if backup_retention < DAY {
            return Err(Error::Invalid("backup retention must be at least a day"));
        }
        Ok(Self {
            retention_ms: retention.map(millis),
            backup_ms: millis(backup_retention),
            lease_ms: millis(Duration::from_secs(15 * 60)),
            max_bytes: 100 * 1024 * 1024,
        })
    }

    pub fn lease(mut self, lease: Duration) -> Self {
        self.lease_ms = millis(lease).max(1);
        self
    }

    pub fn max_bytes(mut self, max: usize) -> Self {
        self.max_bytes = max;
        self
    }
}
