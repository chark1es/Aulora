//! A second worker that stops at a chosen point until it is let go.

use super::World;
use aulora_sync::Engine;
use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::SeqCst},
    },
    time::Duration,
};
use tokio::sync::Semaphore;

#[derive(Clone)]
pub struct Hold {
    reached: Arc<Semaphore>,
    go: Arc<Semaphore>,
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

impl World {
    /// Another worker on this world, held the `nth` time it passes `point`.
    pub async fn held(
        &self,
        point: &'static str,
        nth: u64,
    ) -> (Engine<super::Fake, aulora_files::S3>, Hold) {
        let hold = Hold {
            reached: Arc::new(Semaphore::new(0)),
            go: Arc::new(Semaphore::new(0)),
        };
        let (seen, at) = (Arc::new(AtomicU64::new(0)), hold.clone());
        let probe: aulora_files::Probe = Arc::new(move |here| {
            let stop = here == point && seen.fetch_add(1, SeqCst) == nth;
            let at = at.clone();
            Box::pin(async move {
                if stop {
                    at.reached.add_permits(1);
                    at.go.acquire().await.unwrap().forget();
                }
            })
        });
        let engine = self.base.engine(self, self.shape).await;
        (engine.with_probe(probe), hold)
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
