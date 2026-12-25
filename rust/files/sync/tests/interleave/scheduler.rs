//! Workers as futures that stop at every probe point, and a seeded choice of
//! which one goes on. A worker that neither stands at a point nor has finished
//! is waited for, unless Postgres says it waits on the lock of one that stands
//! still: the choice never depends on how long anything took.

use crate::common::*;
use std::{
    collections::VecDeque,
    pin::Pin,
    sync::{Arc, Mutex},
    task::Poll,
    time::{Duration, Instant},
};
use tokio::sync::oneshot;

/// The probe points a worker stands at, waiting to be let go.
#[derive(Default)]
pub struct Park(Mutex<VecDeque<(&'static str, oneshot::Sender<()>)>>);

impl Park {
    pub fn probe(self: &Arc<Self>) -> aulora_files::Probe {
        let park = self.clone();
        Arc::new(move |point| {
            let park = park.clone();
            Box::pin(async move {
                // A head read beside a chunk in flight runs while the send
                // does: no place to stop one worker's two halves apart.
                if point.ends_with("in-window head") {
                    return;
                }
                let (go, wait) = oneshot::channel();
                park.0.lock().unwrap().push_back((point, go));
                let _ = wait.await;
            })
        })
    }

    pub fn standing(&self) -> Option<&'static str> {
        self.0.lock().unwrap().front().map(|(point, _)| *point)
    }

    fn release(&self) {
        if let Some((_, go)) = self.0.lock().unwrap().pop_front() {
            let _ = go.send(());
        }
    }
}

pub type Work = Pin<Box<dyn Future<Output = ()>>>;

pub struct Slot {
    /// The name Postgres reports for its connections.
    pub app: &'static str,
    pub park: Arc<Park>,
    work: Option<Work>,
}

impl Slot {
    pub fn new(app: &'static str, park: Arc<Park>, work: Work) -> Self {
        Self {
            app,
            park,
            work: Some(work),
        }
    }

    pub fn live(&self) -> bool {
        self.work.is_some()
    }

    pub fn release(&self) {
        self.park.release();
    }

    /// Die where it stands.
    pub fn kill(&mut self) {
        self.work = None;
        self.park = Arc::default();
    }
}

/// Poll the workers, on their own wakers, until none is busy but those that
/// were stuck when last looked at. Says whether any of those still is. One that
/// stands is not polled at all: beside a chunk it would go on reading the head.
async fn settle(slots: &mut [Slot], stuck: &[&str]) -> bool {
    std::future::poll_fn(|context| {
        let (mut busy, mut waiting) = (false, false);
        for slot in slots.iter_mut() {
            if slot.park.standing().is_some() {
                continue;
            }
            if let Some(work) = slot.work.as_mut() {
                if work.as_mut().poll(context).is_ready() {
                    slot.work = None;
                } else if slot.park.standing().is_none() {
                    let known = stuck.contains(&slot.app);
                    busy |= !known;
                    waiting |= known;
                }
            }
        }
        if busy {
            Poll::Pending
        } else {
            Poll::Ready(waiting)
        }
    })
    .await
}

/// One backend waiting for another, as Postgres sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Wait {
    waiter: String,
    waiter_pid: i32,
    holder: String,
    holder_pid: i32,
}

async fn waits(base: &Base) -> Vec<Wait> {
    let rows = sqlx::query_as::<_, (String, i32, String, i32)>(
        "SELECT w.application_name, w.pid, b.application_name, b.pid FROM pg_stat_activity w
         CROSS JOIN LATERAL unnest(pg_blocking_pids(w.pid)) AS p(pid)
         JOIN pg_stat_activity b ON b.pid=p.pid
         WHERE w.datname=current_database() AND w.wait_event_type='Lock'
         ORDER BY w.pid, b.pid",
    )
    .fetch_all(&base.pool)
    .await
    .unwrap();
    rows.into_iter()
        .map(|(waiter, waiter_pid, holder, holder_pid)| Wait {
            waiter,
            waiter_pid,
            holder,
            holder_pid,
        })
        .collect()
}

/// Whether every busy worker waits, directly or through another, on one that
/// stands still. Only then will nothing move until someone is let go.
fn all_stuck(slots: &[Slot], waits: &[Wait]) -> bool {
    let mut still: Vec<&str> = slots
        .iter()
        .filter(|s| s.park.standing().is_some())
        .map(|s| s.app)
        .collect();
    let mut busy: Vec<&str> = slots
        .iter()
        .filter(|s| s.live() && s.park.standing().is_none())
        .map(|s| s.app)
        .collect();
    loop {
        let before = busy.len();
        busy.retain(|app| {
            let held = waits
                .iter()
                .any(|w| w.waiter == *app && still.contains(&w.holder.as_str()));
            if held {
                still.push(app);
            }
            !held
        });
        if busy.is_empty() {
            return true;
        }
        if busy.len() == before {
            return false;
        }
    }
}

/// Who may go on next.
#[derive(Default)]
pub struct Order {
    stuck: Vec<&'static str>,
    waits: Vec<Wait>,
    /// Those that stuck workers wait for. While there are any, only they go on:
    /// Postgres does not say which of two waiters for one row is next, so a
    /// second one would make the outcome depend on timing.
    pub holders: Vec<&'static str>,
}

/// Run until every worker has finished, stands at a point or is stuck behind
/// one that does. `order` holds the last answer, and takes the new one.
pub async fn quiesce(base: &Base, slots: &mut [Slot], order: &mut Order) {
    let started = Instant::now();
    loop {
        let pause = Duration::from_millis(3);
        // Those already stuck are asked about at once, not waited for.
        let settled = tokio::time::timeout(pause, settle(slots, &order.stuck)).await;
        order.stuck.clear();
        order.holders.clear();
        if settled == Ok(false) {
            order.waits.clear();
            return;
        }
        // A wait counts once it has been seen twice. A connection handed back
        // to its pool rolls back a moment later, and holds others up till then.
        let before = std::mem::replace(&mut order.waits, waits(base).await);
        if order.waits == before && all_stuck(slots, &before) {
            let waits = &before;
            let busy = |s: &&Slot| s.live() && s.park.standing().is_none();
            order.stuck = slots.iter().filter(busy).map(|s| s.app).collect();
            let holds = |s: &&Slot| {
                s.park.standing().is_some()
                    && waits
                        .iter()
                        .any(|w| w.holder == s.app && order.stuck.contains(&w.waiter.as_str()))
            };
            order.holders = slots.iter().filter(holds).map(|s| s.app).collect();
            return;
        }
        if started.elapsed() > Duration::from_secs(20) {
            let standing: Vec<_> = slots
                .iter()
                .map(|s| (s.app, s.live(), s.park.standing()))
                .collect();
            panic!("workers are stuck: {standing:?} {before:?}");
        }
    }
}
