//! What someone writes about others for themselves. Every query here is limited
//! to the caller's own notes, so there is nothing else to check.
use super::{open, seal, tell};
use crate::{Answer, Ctx, Error, Handle, Result, State, View, stored_id};
use aulora_api::{
    Id,
    people::{GetNote, MAX_NOTE, Note, NotePage, Notes, WriteNote},
};
use aulora_crypto::Context;
use serde_json::json;

const PAGE: usize = 100;

type Row = (String, String, i64);

fn note(state: &State, author: &Id, (about, body, updated_at): Row) -> Result<Note> {
    let context = Context::user_note(author.as_str(), &about);
    Ok(Note {
        body: open(state, &context, "note", &body),
        about: stored_id(about)?,
        updated_at,
    })
}

const MEANWHILE: &str =
    "You changed this note on another device meanwhile. Look at that one, and then save again.";

impl Handle for WriteNote {
    async fn run(self, ctx: &mut Ctx) -> Result<Option<i64>> {
        let user = ctx.user()?;
        if self.body.chars().count() > MAX_NOTE {
            return Err(Error::invalid(format!(
                "A note can have at most {MAX_NOTE} characters."
            )));
        }
        let written = if self.body.trim().is_empty() {
            remove(ctx, &user, &self).await?;
            None
        } else {
            Some(write(ctx, &user, &self).await?)
        };
        tell(ctx, &user, "note", json!({"id": self.about}));
        Ok(written)
    }
}

/// If it is gone already, that is what they wanted.
async fn remove(ctx: &mut Ctx, user: &Id, note: &WriteNote) -> Result<()> {
    sqlx::query(
        "DELETE FROM member_notes WHERE author_id = $1 AND about_id = $2 AND updated_at = $3",
    )
    .bind(user.as_str())
    .bind(note.about.as_str())
    .bind(note.seen)
    .execute(ctx.db())
    .await?;
    let other: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member_notes WHERE author_id = $1 AND about_id = $2)",
    )
    .bind(user.as_str())
    .bind(note.about.as_str())
    .fetch_one(ctx.db())
    .await?;
    if other {
        return Err(Error::conflict(MEANWHILE));
    }
    Ok(())
}

/// Only over the version that they have seen, which the database compares, so that of two
/// devices at the same moment one is refused.
async fn write(ctx: &mut Ctx, user: &Id, note: &WriteNote) -> Result<i64> {
    let there: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM users WHERE id = $1 AND disabled_at IS NULL)",
    )
    .bind(note.about.as_str())
    .fetch_one(ctx.db())
    .await?;
    if !there {
        return Err(Error::not_found());
    }
    let context = Context::user_note(user.as_str(), note.about.as_str());
    let sealed = seal(&ctx.state, &context, &note.body)?;
    let now = ctx.now;
    let written: Option<i64> = if let Some(seen) = note.seen {
        sqlx::query_scalar(
            "UPDATE member_notes SET body = $3, updated_at = greatest($4, updated_at + 1)
             WHERE author_id = $1 AND about_id = $2 AND updated_at = $5
             RETURNING updated_at",
        )
        .bind(user.as_str())
        .bind(note.about.as_str())
        .bind(sealed)
        .bind(now)
        .bind(seen)
        .fetch_optional(ctx.db())
        .await?
    } else {
        let id = ctx.new_id();
        sqlx::query_scalar(
            "INSERT INTO member_notes (id, author_id, about_id, body, updated_at)
             VALUES ($1, $2, $3, $4, $5) ON CONFLICT (author_id, about_id) DO NOTHING
             RETURNING updated_at",
        )
        .bind(id.as_str())
        .bind(user.as_str())
        .bind(note.about.as_str())
        .bind(sealed)
        .bind(now)
        .fetch_optional(ctx.db())
        .await?
    };
    written.ok_or_else(|| Error::conflict(MEANWHILE))
}

impl Answer for GetNote {
    async fn run(self, view: &mut View) -> Result<Option<Note>> {
        let (state, user) = (view.state.clone(), view.caller.user.clone());
        sqlx::query_as::<_, Row>(
            "SELECT about_id, body, updated_at FROM member_notes
             WHERE author_id = $1 AND about_id = $2",
        )
        .bind(user.as_str())
        .bind(self.about.as_str())
        .fetch_optional(view.db())
        .await?
        .map(|row| note(&state, &user, row))
        .transpose()
    }
}

impl Answer for Notes {
    async fn run(self, view: &mut View) -> Result<NotePage> {
        let (state, user) = (view.state.clone(), view.caller.user.clone());
        let rows = sqlx::query_as::<_, Row>(
            "SELECT about_id, body, updated_at FROM member_notes
             WHERE author_id = $1 AND ($2::text IS NULL OR about_id > $2)
             ORDER BY about_id LIMIT $3",
        )
        .bind(user.as_str())
        .bind(self.after.as_ref().map(Id::as_str))
        .bind(PAGE as i64 + 1)
        .fetch_all(view.db())
        .await?;
        let more = rows.len() > PAGE;
        let items = rows
            .into_iter()
            .take(PAGE)
            .map(|row| note(&state, &user, row))
            .collect::<Result<Vec<_>>>()?;
        Ok(NotePage {
            next: items.last().filter(|_| more).map(|last| last.about.clone()),
            items,
        })
    }
}
