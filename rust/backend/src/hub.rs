//! Wakes readers. Postgres carries the news between servers, and the durable
//! event log carries the content, so a lost or repeated wake is harmless.
use crate::Result;
use aulora_api::Id;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{PgConnection, PgPool, postgres::PgListener};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use tokio::{sync::broadcast, time::Instant};

const CHANNEL: &str = "aulora";
/// Postgres refuses a payload of 8,000 bytes or more.
const MAX_PAYLOAD: usize = 7_900;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Wake {
    /// The stream has new events.
    Stream(String),
    /// Someone's access changed. With no user, anyone's may have.
    Access(Option<Id>),
    /// These attachments are gone, or only their uploader may still read them.
    Released(Vec<Id>),
    /// What the guests of this call or this meeting see may have changed. They follow no stream.
    Guests(Id),
    /// Passed on as it is and never stored. `from` doesn't get it back.
    Signal {
        stream: String,
        kind: String,
        data: Value,
        from: Id,
    },
    /// Wakes may have been lost. Read everything again.
    Resync,
}

/// Longer than any answer takes.
const REMEMBERED: Duration = Duration::from_secs(5 * 60);

/// Whose access changed lately. With no user, anyone's may have.
#[derive(Default)]
struct Changes(Mutex<VecDeque<(Instant, Option<Id>)>>);

impl Changes {
    fn note(&self, now: Instant, wake: &Wake) {
        let user = match wake {
            Wake::Access(user) => user.clone(),
            Wake::Resync => None,
            _ => return,
        };
        let mut changes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        while changes
            .front()
            .is_some_and(|(at, _)| now.saturating_duration_since(*at) > REMEMBERED)
        {
            changes.pop_front();
        }
        changes.push_back((now, user));
    }

    fn concern(&self, now: Instant, user: &Id, since: Instant) -> bool {
        if now.saturating_duration_since(since) > REMEMBERED {
            return true;
        }
        let changes = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let mut later = changes.iter().rev().take_while(|(at, _)| *at >= since);
        later.any(|(_, who)| who.as_ref().is_none_or(|who| who == user))
    }
}

pub struct Hub {
    wakes: broadcast::Sender<Arc<Wake>>,
    changes: Arc<Changes>,
}

impl Hub {
    /// Listens until the pool closes. A lost connection is replaced, and then
    /// every reader catches up.
    pub async fn start(pool: &PgPool) -> Result<Self> {
        let (wakes, _) = broadcast::channel(1024);
        let mut listener = PgListener::connect_with(pool).await?;
        listener.listen(CHANNEL).await?;
        let sender = wakes.clone();
        let changes = Arc::new(Changes::default());
        let noted = changes.clone();
        tokio::spawn(async move {
            loop {
                let wake = match listener.try_recv().await {
                    Ok(Some(news)) => serde_json::from_str(news.payload()).unwrap_or(Wake::Resync),
                    Ok(None) => Wake::Resync,
                    Err(sqlx::Error::PoolClosed) => return,
                    Err(_) => {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        Wake::Resync
                    }
                };
                noted.note(Instant::now(), &wake);
                // Fails only while nobody is connected.
                let _ = sender.send(Arc::new(wake));
            }
        });
        Ok(Self { wakes, changes })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<Wake>> {
        self.wakes.subscribe()
    }

    /// Whether what this account may see can have changed since then.
    pub fn access_changed(&self, user: &Id, since: Instant) -> bool {
        self.changes.concern(Instant::now(), user, since)
    }
}

/// Takes effect on commit.
pub async fn notify(db: &mut PgConnection, wake: &Wake) -> Result<()> {
    let payload = serde_json::to_string(wake)?;
    if payload.len() > MAX_PAYLOAD {
        return Err(crate::Error::invalid("That signal is too large."));
    }
    sqlx::query("SELECT pg_notify($1, $2)")
        .bind(CHANNEL)
        .bind(payload)
        .execute(db)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_concerns_whom_it_names_and_only_from_then_on() {
        let id = |name: &str| Id::new(name).unwrap();
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        let changes = Changes::default();
        changes.note(at(10), &Wake::Stream("list:a".into()));
        changes.note(at(10), &Wake::Access(Some(id("theo"))));
        assert!(changes.concern(at(11), &id("theo"), at(9)));
        assert!(!changes.concern(at(11), &id("theo"), at(11)));
        assert!(!changes.concern(at(11), &id("mira"), at(9)));
        // Lost news can have been about anybody.
        changes.note(at(20), &Wake::Resync);
        assert!(changes.concern(at(21), &id("mira"), at(12)));
        // What nobody can need any more is forgotten, and then nothing is certain.
        changes.note(at(1_000), &Wake::Access(None));
        assert_eq!(changes.0.lock().unwrap().len(), 1);
        assert!(changes.concern(at(1_001), &id("mira"), at(12)));
    }
}
