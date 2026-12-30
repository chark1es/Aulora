//! Named colored tags.
use super::{changed, enter, full, hold};
use crate::{
    Ctx, Error, Handle, Result, State,
    access::{Permission, audit, text},
    content, stored_id,
};
use aulora_api::{
    Id,
    notes::{CreateTag, DeleteTag, MAX_TAG_NAME, MAX_TAGS, Tag, UpdateTag},
};
use aulora_crypto::scope;
use serde_json::json;
use sqlx::PgConnection;

/// Oldest first, or only the `wanted` ones.
pub(super) async fn load(
    state: &State,
    db: &mut PgConnection,
    wanted: Option<Vec<String>>,
) -> Result<Vec<Tag>> {
    sqlx::query_as::<_, (String, String, String, i64)>(
        "SELECT id, name, color, revision FROM note_tags
         WHERE $1::text[] IS NULL OR id = ANY($1) ORDER BY created_at, id",
    )
    .bind(wanted)
    .fetch_all(db)
    .await?
    .into_iter()
    .map(|(id, name, color, revision)| {
        let id = stored_id(id)?;
        let name = content::open(state, scope::NOTE_TAG, &id, &name);
        Ok(Tag {
            id,
            name: name.unwrap_or_default(),
            color,
            revision,
        })
    })
    .collect()
}

/// The same tags, each once. All of them must exist.
pub(super) async fn check(ctx: &mut Ctx, tags: Vec<Id>) -> Result<Vec<String>> {
    let mut unique: Vec<String> = Vec::new();
    for tag in tags {
        if !unique.iter().any(|known| known == tag.as_str()) {
            unique.push(tag.into());
        }
    }
    if unique.len() > MAX_TAGS {
        return Err(Error::invalid("That's too many tags."));
    }
    let known: i64 = sqlx::query_scalar("SELECT count(*) FROM note_tags WHERE id = ANY($1)")
        .bind(&unique)
        .fetch_one(ctx.db())
        .await?;
    if known != unique.len() as i64 {
        return Err(Error::not_found());
    }
    Ok(unique)
}

impl Handle for CreateTag {
    async fn run(self, ctx: &mut Ctx) -> Result<Id> {
        let member = enter(ctx, Permission::EditNotes).await?;
        let name = text(&self.name, "The name", MAX_TAG_NAME, false)?;
        let color = content::color(&self.color)?;
        hold(ctx, true).await?;
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM note_tags")
            .fetch_one(ctx.db())
            .await?;
        if count >= MAX_TAGS as i64 {
            return Err(full("tags", MAX_TAGS));
        }
        let (id, now) = (ctx.new_id(), ctx.now);
        let sealed = content::seal(&ctx.state, scope::NOTE_TAG, &id, &name)?;
        sqlx::query(
            "INSERT INTO note_tags (id, name, color, creator, created_at)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(id.as_str())
        .bind(sealed)
        .bind(color)
        .bind(member.user().as_str())
        .bind(now)
        .execute(ctx.db())
        .await?;
        changed(ctx, "tag", &id);
        Ok(id)
    }
}

impl Handle for UpdateTag {
    async fn run(self, ctx: &mut Ctx) -> Result<i64> {
        enter(ctx, Permission::EditNotes).await?;
        let color = self.color.as_deref().map(content::color).transpose()?;
        let sealed = match &self.name {
            Some(name) => {
                let name = text(name, "The name", MAX_TAG_NAME, false)?;
                Some(content::seal(
                    &ctx.state,
                    scope::NOTE_TAG,
                    &self.tag,
                    &name,
                )?)
            }
            None => None,
        };
        hold(ctx, true).await?;
        let revision: i64 = sqlx::query_scalar("SELECT revision FROM note_tags WHERE id = $1")
            .bind(self.tag.as_str())
            .fetch_optional(ctx.db())
            .await?
            .ok_or_else(Error::not_found)?;
        if revision != self.revision {
            return Err(Error::conflict(
                "This tag was changed meanwhile. Look at it before you change it.",
            ));
        }
        let revision: i64 = sqlx::query_scalar(
            "UPDATE note_tags SET name = coalesce($2, name), color = coalesce($3, color),
                revision = revision + 1 WHERE id = $1 RETURNING revision",
        )
        .bind(self.tag.as_str())
        .bind(sealed)
        .bind(color)
        .fetch_one(ctx.db())
        .await?;
        changed(ctx, "tag", &self.tag);
        Ok(revision)
    }
}

impl Handle for DeleteTag {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        enter(ctx, Permission::DeleteNotes).await?;
        hold(ctx, true).await?;
        let find = "SELECT revision FROM note_tags WHERE id = $1";
        let revision: Option<i64> = sqlx::query_scalar(find)
            .bind(self.tag.as_str())
            .fetch_optional(ctx.db())
            .await?;
        content::as_seen(self.revision, revision.ok_or_else(Error::not_found)?)?;
        let gone = sqlx::query("DELETE FROM note_tags WHERE id = $1")
            .bind(self.tag.as_str())
            .execute(ctx.db())
            .await?;
        if gone.rows_affected() == 0 {
            return Err(Error::not_found());
        }
        // Not a new revision of each note, as in 1.x. At most 2,000 rows.
        sqlx::query(
            "UPDATE notes SET tag_ids = array_remove(tag_ids, $1) WHERE tag_ids @> ARRAY[$1]",
        )
        .bind(self.tag.as_str())
        .execute(ctx.db())
        .await?;
        changed(ctx, "tag", &self.tag);
        audit(ctx, "workspaceNotes.deleteTag", Some(&self.tag), json!({})).await
    }
}
