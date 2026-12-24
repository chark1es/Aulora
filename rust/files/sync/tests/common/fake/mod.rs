//! A deterministic Drive, built from the behaviour the gate document records
//! (facts A–X) and the things it leaves open (A1–A15), never from what the
//! engine expects. It keeps its own true history, which the engine cannot
//! read, and notes every call the plan forbids.

mod api;
mod faults;
mod state;
mod upload;
mod world;

pub use faults::{Effect, Failure, Kind, Lie, Side};
pub use state::{State, Write, Writer};

use super::Clock;
use sqlx::PgPool;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
};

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

    async fn audit(&self, session: &str, payload: bool) {
        let pool = self.audit.lock().unwrap().clone();
        let Some(pool) = pool else { return };
        let row = sqlx::query_as::<_, (String, bool)>(
            "SELECT state,completion_known FROM drive_sessions WHERE id=$1",
        )
        .bind(session)
        .fetch_optional(&pool)
        .await
        .unwrap();
        match row {
            Some((state, _)) if state == "active" => {}
            Some((state, known)) if !payload && state == "outstanding" && !known => {}
            other => self.violate(format!(
                "a {} on a session that is {other:?}",
                if payload {
                    "payload byte"
                } else {
                    "status query"
                }
            )),
        }
    }
}
