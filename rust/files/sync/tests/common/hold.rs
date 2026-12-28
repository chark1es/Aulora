//! A second worker that stops at a chosen point until it is let go.

use super::World;
use aulora_drive_sync::Engine;
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::SeqCst},
    },
    time::Duration,
};
use tokio::sync::{Mutex, Semaphore};

#[derive(Clone)]
pub struct Hold {
    reached: Arc<Semaphore>,
    go: Arc<Semaphore>,
    /// Taken while the worker stands. Whatever it does beside that point, such
    /// as reading the head during a chunk, stands still too.
    still: Arc<Mutex<()>>,
}

impl Hold {
    /// Wait until the worker is standing at its point.
    pub async fn reached(&self) {
        self.reached.acquire().await.unwrap().forget();
    }

    pub fn release(&self) {
        self.go.add_permits(1);
    }
}

/// What stops whoever passes `point` the `nth` time.
fn stop_at(point: &'static str, nth: u64) -> (aulora_files::Probe, Hold) {
    let hold = Hold {
        reached: Arc::new(Semaphore::new(0)),
        go: Arc::new(Semaphore::new(0)),
        still: Arc::default(),
    };
    let (seen, at) = (Arc::new(AtomicU64::new(0)), hold.clone());
    let probe: aulora_files::Probe = Arc::new(move |here| {
        let stop = here == point && seen.fetch_add(1, SeqCst) == nth;
        let at = at.clone();
        Box::pin(async move {
            let _still = at.still.lock().await;
            if stop {
                at.reached.add_permits(1);
                at.go.acquire().await.unwrap().forget();
            }
        })
    });
    (probe, hold)
}

impl World {
    /// Another worker on this world, held at `point` of a commit in the log, with its locks.
    pub async fn held_in_the_log(
        &self,
        point: &'static str,
    ) -> (Engine<super::Fake, aulora_files::S3>, Hold) {
        let (probe, hold) = stop_at(point, 0);
        let mut base = self.base.clone();
        base.files = base.files.with_probe(probe);
        (base.engine(self, self.shape).await, hold)
    }

    /// Another worker on this world, held the `nth` time it passes `point`.
    pub async fn held(
        &self,
        point: &'static str,
        nth: u64,
    ) -> (Engine<super::Fake, aulora_files::S3>, Hold) {
        let (probe, hold) = stop_at(point, nth);
        let engine = self.base.engine(self, self.shape).await;
        (engine.with_probe(probe), hold)
    }

    /// Return once the rows of `query` satisfy `enough`.
    pub async fn until(&self, query: &str, enough: impl Fn(&[String]) -> bool) {
        for _ in 0..2000 {
            if enough(&self.texts(query).await) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("never came: {query}");
    }

    /// Return once a transaction of this database waits on another's lock.
    pub async fn blocked(&self) {
        let waiting = "SELECT count(*) FROM pg_stat_activity
             WHERE datname=current_database() AND cardinality(pg_blocking_pids(pid))>0";
        for _ in 0..2000 {
            let n: i64 = sqlx::query_scalar(waiting)
                .fetch_one(&self.base.pool)
                .await
                .unwrap();
            if n > 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("nothing ever waited on a lock");
    }
}
