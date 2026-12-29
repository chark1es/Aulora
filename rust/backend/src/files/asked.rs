//! What a request was, written in the same step as the version that came of it. The log knows a
//! save by its bytes, and a repeat can't always bring them again: an editor makes them anew, and an
//! upload is gone a day after its last use.
use super::{log, picked};
use crate::{Caller, Result, State};
use aulora_api::{Id, files::Saved};
use aulora_files::{Attach, Receipt, Step};
use sqlx::PgConnection;

/// An edit. There is a row for it only if its version was saved, so nothing that somebody else
/// saved under the same ID can pass for it.
pub(super) struct Noted {
    pub file: Id,
    pub save: Id,
    /// Of everything that was asked.
    pub digest: Vec<u8>,
    pub merged: bool,
    pub stale_charts: bool,
}

impl Attach for Noted {
    fn lock<'a>(&'a self, _: &'a mut PgConnection) -> Step<'a> {
        Box::pin(async { Ok(()) })
    }

    fn record<'a>(&'a self, db: &'a mut PgConnection, _: &'a Receipt) -> Step<'a> {
        Box::pin(async move {
            sqlx::query("INSERT INTO file_edits VALUES ($1, $2, $3, $4, $5)")
                .bind(self.file.as_str())
                .bind(self.save.as_str())
                .bind(&self.digest)
                .bind(self.merged)
                .bind(self.stale_charts)
                .execute(db)
                .await?;
            Ok(())
        })
    }
}

/// A request whose bytes come from somewhere else and can be gone when it is repeated.
pub(super) struct Asked {
    file: Id,
    save: Id,
    digest: Vec<u8>,
}

impl Asked {
    /// `asked` is all that makes it this request and no other.
    pub async fn new(
        state: &State,
        caller: &Caller,
        (file, save): (&Id, &Id),
        asked: &impl serde::Serialize,
    ) -> Result<Self> {
        let asked = serde_json::to_vec(&(&caller.user, asked))?;
        Ok(Self {
            file: file.clone(),
            save: save.clone(),
            digest: log(state).await?.digests().tag("asked", &asked),
        })
    }

    /// What it came to, if this is a repeat.
    pub async fn done(&self, state: &State, caller: &Caller) -> Result<Option<Saved>> {
        let known: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM file_asked
             WHERE file_id = $1 AND save_id = $2 AND digest = $3)",
        )
        .bind(self.file.as_str())
        .bind(self.save.as_str())
        .bind(&self.digest)
        .fetch_one(state.pool())
        .await?;
        if !known {
            return Ok(None);
        }
        picked::done(state, caller, &self.file, self.save.as_str()).await
    }
}

impl Attach for Asked {
    fn lock<'a>(&'a self, _: &'a mut PgConnection) -> Step<'a> {
        Box::pin(async { Ok(()) })
    }

    fn record<'a>(&'a self, db: &'a mut PgConnection, _: &'a Receipt) -> Step<'a> {
        Box::pin(async move {
            sqlx::query("INSERT INTO file_asked VALUES ($1, $2, $3)")
                .bind(self.file.as_str())
                .bind(self.save.as_str())
                .bind(&self.digest)
                .execute(db)
                .await?;
            Ok(())
        })
    }
}
