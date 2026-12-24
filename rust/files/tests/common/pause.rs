//! Holding a command at a named point.

use super::within;
use aulora_files::Probe;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering::SeqCst},
};
use tokio::sync::Semaphore;

/// Stop a command at a named point until released, the first time only.
pub struct Pause {
    point: &'static str,
    armed: AtomicBool,
    reached: Semaphore,
    released: Semaphore,
}

impl Pause {
    pub fn at(point: &'static str) -> Arc<Self> {
        Arc::new(Self {
            point,
            armed: AtomicBool::new(true),
            reached: Semaphore::new(0),
            released: Semaphore::new(0),
        })
    }

    pub fn probe(self: &Arc<Self>) -> Probe {
        let pause = self.clone();
        Arc::new(move |point| {
            let pause = pause.clone();
            Box::pin(async move {
                if point == pause.point && pause.armed.swap(false, SeqCst) {
                    pause.reached.add_permits(1);
                    pause.released.acquire().await.unwrap().forget();
                }
            })
        })
    }

    pub async fn reached(&self) {
        within(self.reached.acquire()).await.unwrap().forget();
    }

    pub fn release(&self) {
        self.released.add_permits(1);
    }
}
