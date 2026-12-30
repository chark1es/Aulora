//! Names, places, sharing and deletion: what changes no content.
use super::{
    format_of,
    host::seal_name,
    rights::{self, Details, Hold},
    tells::{is_looked_at, versions},
};
use crate::{Ctx, Error, Handle, Result, access, bots};
use aulora_api::{
    Id,
    files::{Delete, FilePlace, Move, Person, Rename, Share, Undelete},
};
use serde_json::json;

/// For this long a deleted file can be brought back.
pub(super) const KEPT_MS: i64 = 30 * 24 * 60 * 60 * 1000;

/// Locks the policy and then the file, for somebody who may manage it.
async fn manage(ctx: &mut Ctx, file: &Id, deleted: bool) -> Result<Details> {
    let (user, now) = (ctx.user()?, ctx.now);
    rights::hold_policy(ctx.db()).await?;
    // At once for writing, so that two of these can't both hold it for reading.
    sqlx::query("SELECT 1 FROM file_details WHERE file_id = $1 FOR UPDATE")
        .bind(file.as_str())
        .execute(ctx.db())
        .await?;
    let right = rights::of(ctx.db(), &user, file.as_str(), Hold::No, now).await?;
    if right.deleted && !right.manage {
        return Err(Error::not_found());
    }
    if !right.manage {
        return Err(Error::denied());
    }
    if right.deleted != deleted {
        return Err(Error::not_found());
    }
    let found = rights::details(ctx.db(), file.as_str(), Hold::No).await?;
    found.ok_or_else(Error::not_found)
}

const UNSEEN: &str = "There is a version of this file that wasn’t looked at yet. Try again.";

/// Nobody new may read a version that nobody has looked at. `looked` says how many there were then.
/// The file is locked, so none comes before this change is done, and whoever saves one after it
/// knows who reads it.
async fn was_looked_at(ctx: &mut Ctx, file: &Id, looked: Option<i64>) -> Result<()> {
    let format: String = sqlx::query_scalar("SELECT format FROM files WHERE id = $1")
        .bind(file.as_str())
        .fetch_one(ctx.db())
        .await?;
    if !is_looked_at(format_of(&format)?) || looked == Some(versions(ctx.db(), file).await?) {
        Ok(())
    } else {
        Err(Error::conflict(UNSEEN))
    }
}

/// Tells whoever has the file open, and every list that it is in now or was before. The event of
/// the file's own stream has each socket that follows it prove its access once more, which ends
/// it for whoever has lost that. Nobody else's rights are another now, so no other stream is
/// looked at.
pub(super) async fn announce(
    ctx: &mut Ctx,
    file: &Id,
    kind: &'static str,
    before: Vec<String>,
    place: &FilePlace,
) -> Result<()> {
    ctx.emit(format!("file:{file}"), kind, json!({}));
    let mut shelves = rights::shelves(ctx.db(), file.as_str(), place).await?;
    shelves.extend(before);
    shelves.sort();
    shelves.dedup();
    for shelf in shelves {
        ctx.emit(shelf, "file", json!({"file": file}));
    }
    Ok(())
}

/// Moves the generation on, so that a save that was allowed before starts again.
async fn bump(ctx: &mut Ctx, file: &Id) -> Result<()> {
    sqlx::query("UPDATE file_details SET generation = generation + 1 WHERE file_id = $1")
        .bind(file.as_str())
        .execute(ctx.db())
        .await?;
    Ok(())
}

/// A bot is taken off these files, because it serves somebody from now on who can't open them.
/// The caller holds policy alone.
pub(crate) async fn bot_leaves(ctx: &mut Ctx, bot: &Id, files: &[Id]) -> Result<()> {
    for file in files {
        sqlx::query("SELECT 1 FROM file_details WHERE file_id = $1 FOR UPDATE")
            .bind(file.as_str())
            .execute(ctx.db())
            .await?;
        let Some(found) = rights::details(ctx.db(), file.as_str(), Hold::No).await? else {
            continue;
        };
        let before = rights::shelves(ctx.db(), file.as_str(), &found.place).await?;
        for sql in [
            "DELETE FROM file_people WHERE file_id = $1 AND user_id = $2",
            "DELETE FROM file_notices WHERE file_id = $1 AND member = $2",
        ] {
            sqlx::query(sql)
                .bind(file.as_str())
                .bind(bot.as_str())
                .execute(ctx.db())
                .await?;
        }
        bump(ctx, file).await?;
        announce(ctx, file, "access", before, &found.place).await?;
    }
    Ok(())
}

impl Handle for Rename {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let found = manage(ctx, &self.file, false).await?;
        let name = self.name.trim();
        if name.is_empty() || name.len() > 255 || name.chars().any(char::is_control) {
            return Err(Error::invalid("That name can't be used for a file."));
        }
        let sealed = seal_name(&ctx.state, self.file.as_str(), name)?;
        sqlx::query("UPDATE files SET name = $2 WHERE id = $1")
            .bind(self.file.as_str())
            .bind(sealed)
            .execute(ctx.db())
            .await?;
        announce(ctx, &self.file, "details", Vec::new(), &found.place).await
    }
}

impl Handle for Move {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let found = manage(ctx, &self.file, false).await?;
        if found.place == self.place {
            return Ok(());
        }
        let (user, now) = (ctx.user()?, ctx.now);
        rights::accepts(ctx.db(), &user, &self.place, now).await?;
        // Only its owner takes a file out of everybody's sight.
        if self.place == FilePlace::Private && found.owner != user {
            return Err(Error::denied());
        }
        let before = rights::shelves(ctx.db(), self.file.as_str(), &found.place).await?;
        let channel = match &self.place {
            FilePlace::Private => None,
            FilePlace::Channel(id) => Some(id.as_str()),
        };
        if channel.is_some() {
            was_looked_at(ctx, &self.file, self.looked).await?;
        }
        sqlx::query("UPDATE file_details SET channel_id = $2 WHERE file_id = $1")
            .bind(self.file.as_str())
            .bind(channel)
            .execute(ctx.db())
            .await?;
        bump(ctx, &self.file).await?;
        // Whoever only saw it in its channel has lost it, and a bot can be named on it.
        let named = rights::named(ctx.db(), self.file.as_str()).await?;
        bots::shared(ctx, &named, &named).await?;
        announce(ctx, &self.file, "access", before, &self.place).await
    }
}

impl Handle for Share {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let found = manage(ctx, &self.file, false).await?;
        let before = rights::shelves(ctx.db(), self.file.as_str(), &found.place).await?;
        let file = self.file.as_str();
        rights::are_still(ctx.db(), file, &self.seen).await?;
        let has_it = |person: &Person| {
            person.user == found.owner || self.seen.iter().any(|own| own.user == person.user)
        };
        if !self.people.iter().all(has_it) {
            was_looked_at(ctx, &self.file, self.looked).await?;
        }
        let had = rights::named(ctx.db(), file).await?;
        rights::set_people(ctx.db(), file, &found.owner, &self.people).await?;
        bump(ctx, &self.file).await?;
        let has = rights::named(ctx.db(), file).await?;
        bots::shared(ctx, &had, &has).await?;
        announce(ctx, &self.file, "access", before, &found.place).await
    }
}

impl Handle for Delete {
    const REVOKES: bool = true;

    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let found = manage(ctx, &self.file, false).await?;
        let now = ctx.now;
        sqlx::query("UPDATE file_details SET deleted_at = $2 WHERE file_id = $1")
            .bind(self.file.as_str())
            .bind(now)
            .execute(ctx.db())
            .await?;
        bump(ctx, &self.file).await?;
        announce(ctx, &self.file, "access", Vec::new(), &found.place).await?;
        access::audit(ctx, "file.delete", Some(&self.file), json!({})).await
    }
}

impl Handle for Undelete {
    async fn run(self, ctx: &mut Ctx) -> Result<()> {
        let found = manage(ctx, &self.file, true).await?;
        let now = ctx.now;
        if found.deleted_at.is_none_or(|at| at <= now - KEPT_MS) {
            return Err(Error::not_found());
        }
        sqlx::query("UPDATE file_details SET deleted_at = NULL WHERE file_id = $1")
            .bind(self.file.as_str())
            .execute(ctx.db())
            .await?;
        bump(ctx, &self.file).await?;
        announce(ctx, &self.file, "access", Vec::new(), &found.place).await?;
        access::audit(ctx, "file.undelete", Some(&self.file), json!({})).await
    }
}
