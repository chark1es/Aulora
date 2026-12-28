//! Durable events after a cursor. NOTIFY only says to look again.

use crate::{Actor, Error, Files, ObjectStore, tx};
use std::time::Duration;
use tokio::sync::watch;

/// How often a quiet subscription looks anyway, in case a wake-up was lost.
const CATCH_UP: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    Created,
    /// The head advanced to this revision.
    Head,
    /// This revision was saved as a sibling; the head did not move.
    Conflict,
    /// The head advanced to this resolution.
    Resolved,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub seq: i64,
    pub kind: EventKind,
    pub revision: i64,
    pub conflict: Option<i64>,
}

fn event((seq, kind, revision, conflict): (i64, String, i64, Option<i64>)) -> Event {
    let kind = match kind.as_str() {
        "created" => EventKind::Created,
        "head" => EventKind::Head,
        "conflict" => EventKind::Conflict,
        _ => EventKind::Resolved,
    };
    Event {
        seq,
        kind,
        revision,
        conflict,
    }
}

pub struct Subscription<S> {
    files: Files<S>,
    actor: Actor,
    file: String,
    cursor: i64,
    wake: watch::Receiver<()>,
}

impl<S: ObjectStore> Files<S> {
    /// Events of `file` after `cursor`; 0 replays them all.
    pub async fn subscribe(
        &self,
        actor: &Actor,
        file: &str,
        cursor: i64,
    ) -> Result<Subscription<S>, Error> {
        let mut db = tx::snapshot(&self.pool).await?;
        self.reader(&mut db, actor, file, false).await?;
        Ok(Subscription {
            files: self.clone(),
            actor: actor.clone(),
            file: file.to_owned(),
            cursor,
            // The listener is already registered, so nothing falls between.
            wake: self.wake.clone(),
        })
    }
}

impl<S: ObjectStore> Subscription<S> {
    /// What is committed past the cursor, up to a page. Fails once access is
    /// gone.
    pub async fn drain(&mut self) -> Result<Vec<Event>, Error> {
        let mut db = tx::snapshot(&self.files.pool).await?;
        let (access, _) = self
            .files
            .reader(&mut db, &self.actor, &self.file, false)
            .await?;
        let rows = sqlx::query_as(
            "SELECT seq,kind,revision_id,conflict_id FROM file_events
             WHERE workspace=$1 AND stream_id=$2 AND seq>$3 ORDER BY seq LIMIT 100",
        )
        .bind(&access.workspace)
        .bind(&self.file)
        .bind(self.cursor)
        .fetch_all(&mut *db)
        .await?;
        let events: Vec<Event> = rows.into_iter().map(event).collect();
        if let Some(last) = events.last() {
            self.cursor = last.seq;
        }
        Ok(events)
    }

    /// Wait until there is at least one new event.
    pub async fn next(&mut self) -> Result<Vec<Event>, Error> {
        loop {
            self.wake.mark_unchanged();
            let events = self.drain().await?;
            if !events.is_empty() {
                return Ok(events);
            }
            tokio::select! {
                _ = self.wake.changed() => {}
                () = tokio::time::sleep(CATCH_UP) => {}
            }
        }
    }
}
