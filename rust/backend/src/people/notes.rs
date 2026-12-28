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

impl Handle for WriteNote {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let (user, now) = (ctx.user()?, ctx.now);
        if self.body.chars().count() > MAX_NOTE {
            return Err(Error::invalid(format!(
                "A note can have at most {MAX_NOTE} characters."
            )));
        }
        if self.body.trim().is_empty() {
            sqlx::query("DELETE FROM member_notes WHERE author_id = $1 AND about_id = $2")
                .bind(user.as_str())
                .bind(self.about.as_str())
                .execute(ctx.db())
                .await?;
        } else {
            let context = Context::user_note(user.as_str(), self.about.as_str());
            let sealed = seal(&ctx.state, &context, &self.body)?;
            let id = ctx.new_id();
            let written = sqlx::query(
                "INSERT INTO member_notes (id, author_id, about_id, body, updated_at)
                 SELECT $1, $2, id, $4, $5 FROM users WHERE id = $3 AND disabled_at IS NULL
                 ON CONFLICT (author_id, about_id) DO UPDATE SET body = $4, updated_at = $5",
            )
            .bind(id.as_str())
            .bind(user.as_str())
            .bind(self.about.as_str())
            .bind(sealed)
            .bind(now)
            .execute(ctx.db())
            .await?;
            if written.rows_affected() == 0 {
                return Err(Error::not_found());
            }
        }
        tell(ctx, &user, "note", json!({"id": self.about}));
        Ok(())
    }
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
