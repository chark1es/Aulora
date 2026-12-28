//! Wakes readers. Postgres carries the news between servers, and the durable
//! event log carries the content, so a lost or repeated wake is harmless.
use crate::Result;
use aulora_api::Id;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::{PgConnection, PgPool, postgres::PgListener};
use std::{sync::Arc, time::Duration};
use tokio::sync::broadcast;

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

pub struct Hub {
    wakes: broadcast::Sender<Arc<Wake>>,
}

impl Hub {
    /// Listens until the pool closes. A lost connection is replaced, and then
    /// every reader catches up.
    pub async fn start(pool: &PgPool) -> Result<Self> {
        let (wakes, _) = broadcast::channel(1024);
        let mut listener = PgListener::connect_with(pool).await?;
        listener.listen(CHANNEL).await?;
        let sender = wakes.clone();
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
                // Fails only while nobody is connected.
                let _ = sender.send(Arc::new(wake));
            }
        });
        Ok(Self { wakes })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<Wake>> {
        self.wakes.subscribe()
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
