//! A deterministic Drive, built from the behaviour the gate document records
//! (facts A–X) and the things it leaves open (A1–A15), never from what the
//! engine expects. It keeps its own true history, which the engine cannot
//! read, and notes every call the plan forbids.

mod api;
mod faults;
mod revisions;
mod sharing;
mod state;
mod upload;
mod world;

pub use faults::{Effect, Failure, Kind, Lie, Side};
pub use state::{Fate, PinRequest, Rev, State, Write, Writer};
pub use world::rfc3339;

use super::Clock;
use sqlx::PgPool;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
};

/// State, completion known, the last payload's deadline, time and takeover,
/// whether the file is a copy whose access was due for a look before that payload,
/// and the ledger's newest row when the push's last chunk was recorded last.
type Journal = (String, bool, Option<i64>, i64, bool, bool, Option<i64>);

/// What the journal says of whoever makes a request.
#[derive(Clone, Copy, Debug, Default)]
struct Sender {
    /// The one residual the gate discloses (I19, L5): stalled between its fence
    /// and its send until the request's deadline and margin were over.
    paused: bool,
    /// When the session's last payload was recorded.
    recorded_at: i64,
    /// Another worker had the session before, and may still be sending.
    taken_over: bool,
    /// The ledger's newest row when a last chunk was recorded last. Each one has
    /// a pre-check of its own in the ledger, so no two share a row.
    newest: Option<i64>,
}

impl Sender {
    /// Which send this is, by its row. Its time wouldn't say: the clock can stand still between
    /// two. After a takeover the journal's last one may be another worker's.
    fn sent_seq(&self) -> Option<i64> {
        self.newest.filter(|_| !self.paused && !self.taken_over)
    }
}

type Hook = Arc<dyn Fn(&Fake, Kind, Side) + Send + Sync>;

pub struct Fake {
    state: Mutex<State>,
    pub clock: Arc<Clock>,
    hook: Mutex<Option<Hook>>,
    /// Where the state is kept, so that it outlives a killed engine.
    persist: Option<PathBuf>,
    /// Lets the fake hold each session request against the engine's own
    /// journal: a payload byte may only go to an `active` session.
    audit: Mutex<Option<PgPool>>,
}

impl Fake {
    pub fn new(clock: Arc<Clock>) -> Self {
        Self::from_state(clock, State::default(), None)
    }

    fn from_state(clock: Arc<Clock>, state: State, persist: Option<PathBuf>) -> Self {
        Self {
            state: Mutex::new(state),
            clock,
            hook: Mutex::new(None),
            persist,
            audit: Mutex::new(None),
        }
    }

    pub fn load(clock: Arc<Clock>, path: PathBuf) -> Self {
        let state = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        Self::from_state(clock, state, Some(path))
    }

    /// Write the state out for another process to take up.
    pub fn save_to(&self, path: &std::path::Path) {
        std::fs::write(path, serde_json::to_vec(&*self.state()).unwrap()).unwrap();
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn save(&self) {
        if let Some(path) = &self.persist {
            let next = path.with_extension("next");
            std::fs::write(&next, serde_json::to_vec(&*self.state()).unwrap()).unwrap();
            std::fs::rename(next, path).unwrap();
        }
    }

    pub fn set_hook(&self, hook: impl Fn(&Fake, Kind, Side) + Send + Sync + 'static) {
        *self.hook.lock().unwrap() = Some(Arc::new(hook));
    }

    pub fn clear_hook(&self) {
        *self.hook.lock().unwrap() = None;
    }

    fn hook(&self, kind: Kind, side: Side) {
        let hook = self.hook.lock().unwrap().clone();
        if let Some(hook) = hook {
            hook(self, kind, side);
        }
    }

    pub fn audit_with(&self, pool: PgPool) {
        *self.audit.lock().unwrap() = Some(pool);
    }

    pub fn violate(&self, what: impl Into<String>) {
        self.state().violations.push(what.into());
    }

    /// Hold a request against the journal, and say who seems to be sending.
    ///
    /// The query runs as a task of its own: a send that is not being polled
    /// meanwhile must not keep the virtual clock held.
    async fn audit(&self, session: &str, payload: bool) -> Sender {
        let pool = self.audit.lock().unwrap().clone();
        let Some(pool) = pool else {
            return Sender::default();
        };
        let (held, session) = (self.clock.hold(), session.to_owned());
        let task = tokio::spawn(async move {
            let row = sqlx::query_as::<_, Journal>(
                "SELECT state,completion_known,payload_until,coalesce(payload_at,0),
                 prior_lease_until>0, coalesce((SELECT c.look_at<payload_at FROM drive_copies c
                   WHERE c.copy_link=link_id), false),
                 (SELECT max(w.sent_seq) FROM drive_windows w
                   WHERE w.operation=drive_sessions.operation AND w.sent_at IS NOT NULL)
                 FROM drive_sessions WHERE id=$1",
            )
            .bind(session)
            .fetch_optional(&pool)
            .await
            .unwrap();
            drop(held);
            row
        });
        let row = task.await.unwrap();
        let mut sender = Sender::default();
        if let Some((_, _, _, recorded_at, taken_over, due, newest)) = row {
            (sender.recorded_at, sender.taken_over) = (recorded_at, taken_over);
            sender.newest = newest;
            if payload && due {
                self.violate("content sent to a copy before looking at who may see it");
            }
        }
        match row {
            Some((state, ..)) if state == "active" => {}
            Some((state, known, ..)) if !payload && state == "outstanding" && !known => {}
            Some((_, _, Some(until), ..)) if payload && self.clock.now() >= until + 30_000 => {
                sender.paused = true;
            }
            other => {
                let what = if payload {
                    "payload byte"
                } else {
                    "status query"
                };
                self.violate(format!("a {what} on a session that is {other:?}"));
            }
        }
        sender
    }
}
