//! Says how far a long step is, so that it doesn't look stuck.
use sqlx::PgPool;
use std::{
    io::{self, Read},
    time::{Duration, Instant},
};

pub(super) const EVERY: Duration = Duration::from_secs(5);
/// How long one piece of work can be silent.
const PATIENCE: Duration = Duration::from_secs(10);

/// What one transaction has written so far, asked on another connection.
pub(super) struct Written<'a> {
    pool: &'a PgPool,
    count: &'static str,
    before: i64,
    rows: u64,
}

impl<'a> Written<'a> {
    /// `count` is a number that grows with each row, for a part with this many `rows`.
    pub async fn new(pool: &'a PgPool, count: &'static str, rows: u64) -> sqlx::Result<Self> {
        let before = sqlx::query_scalar(count).fetch_one(pool).await?;
        Ok(Self {
            pool,
            count,
            before,
            rows,
        })
    }

    /// `None` if there is no answer in time. The work itself doesn't depend on it.
    async fn line(&self) -> Option<String> {
        let count = sqlx::query_scalar(self.count).fetch_one(self.pool);
        let count: i64 = tokio::time::timeout(EVERY, count).await.ok()?.ok()?;
        Some(written(count.abs_diff(self.before), self.rows))
    }
}

/// The count can be a little ahead, because each connection counts in blocks.
fn written(done: u64, rows: u64) -> String {
    let done = done.min(rows);
    let share = done as f64 / rows.max(1) as f64 * 100.0;
    format!("{done} written ({share:.0}%)")
}

/// Waits for a long piece of work, and says now and then that it goes on, and how far it
/// is if something counts that.
pub(super) async fn watched<T>(
    what: &str,
    so_far: Option<&Written<'_>>,
    work: impl Future<Output = T>,
) -> T {
    let started = Instant::now();
    tokio::pin!(work);
    loop {
        match tokio::time::timeout(PATIENCE, &mut work).await {
            Ok(done) => return done,
            Err(_) => {
                let line = match so_far {
                    Some(so_far) => so_far.line().await,
                    None => None,
                };
                let line = line.map_or(String::new(), |line| format!(", {line}"));
                let time = started.elapsed().as_secs();
                eprintln!("{what}{line}, for {time} seconds now");
            }
        }
    }
}

/// Counts the bytes of one step, and prints a line now and then.
pub(super) struct Meter {
    what: String,
    done: u64,
    total: u64,
    started: Instant,
    /// What was done before this run, which says nothing about its speed.
    before: u64,
    said: Instant,
}

/// As an operator reads it: `812 MB` or `12.4 GB`.
fn size(bytes: u64) -> String {
    let mega = bytes as f64 / 1e6;
    if mega < 1000.0 {
        format!("{mega:.0} MB")
    } else {
        format!("{:.1} GB", mega / 1000.0)
    }
}

impl Meter {
    pub fn new(what: impl Into<String>, before: u64, total: u64) -> Self {
        let now = Instant::now();
        Self {
            what: what.into(),
            done: before,
            total,
            started: now,
            before,
            said: now,
        }
    }

    pub fn add(&mut self, bytes: u64) {
        self.done = self.done.saturating_add(bytes);
        if self.said.elapsed() >= EVERY {
            self.said = Instant::now();
            eprintln!("{}", self.line(self.started.elapsed()));
        }
    }

    fn line(&self, time: Duration) -> String {
        let (done, total) = (size(self.done), size(self.total));
        let share = self.done as f64 / self.total.max(1) as f64 * 100.0;
        let speed = (self.done - self.before) as f64 / 1e6 / time.as_secs_f64().max(0.001);
        let share = share.min(100.0);
        format!(
            "{}: {done} of {total} ({share:.0}%), {speed:.0} MB/s",
            self.what
        )
    }
}

/// Counts what is read through it.
pub(super) struct Counted<'a, R> {
    pub from: R,
    pub meter: &'a mut Meter,
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.from.read(buffer)?;
        self.meter.add(count as u64);
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_says_how_much_of_it_is_written() {
        assert_eq!(written(0, 2_500_000), "0 written (0%)");
        assert_eq!(written(1_240_000, 2_500_000), "1240000 written (50%)");
        assert_eq!(written(2_500_900, 2_500_000), "2500000 written (100%)");
        assert_eq!(written(0, 0), "0 written (0%)");
    }

    #[test]
    fn a_line_has_what_is_done_and_what_there_is() {
        let mut meter = Meter::new("copying files", 1_000_000_000, 12_400_000_000);
        let mut from = Counted {
            from: &[7u8; 5000][..],
            meter: &mut meter,
        };
        assert_eq!(io::copy(&mut from, &mut io::sink()).unwrap(), 5000);
        assert_eq!(meter.done, 1_000_005_000);
        meter.add(2_099_995_000);
        let line = meter.line(Duration::from_secs(10));
        assert_eq!(line, "copying files: 3.1 GB of 12.4 GB (25%), 210 MB/s");
        let empty = Meter::new("nothing", 0, 0).line(Duration::ZERO);
        assert_eq!(empty, "nothing: 0 MB of 0 MB (0%), 0 MB/s");
    }
}
