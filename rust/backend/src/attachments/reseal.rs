//! The bytes of uploads after a change of the server's key. Unlike the versions of a
//! file with a history, whose own keys are sealed, each part of an upload is sealed with
//! the server's key itself. So every one is read, sealed again and stored under a new
//! name, and the old object goes like any deleted one.
use super::{
    room,
    storage::Storage,
    store::Part,
    upload::{self, doom},
};
use crate::{Ctx, Error, Result, State, new_id, reseal};
use anyhow::anyhow;
use aulora_crypto::{Context, FileHead};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use tokio::time::Instant;

/// The version of the key in the clear start of a sealed object.
pub(super) fn version(sealed: &[u8]) -> Option<String> {
    let (head, _) = FileHead::parse(sealed).ok()??;
    Some(head.version().to_owned())
}

/// How many parts still need this version, as far as anybody has looked.
pub(crate) async fn sealed_by(db: &mut PgConnection, version: &str) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM attachment_objects
         WHERE state = 'stored' AND (key_version IS NULL OR key_version = $1)",
    )
    .bind(version)
    .fetch_one(db)
    .await?)
}

/// The versions that the parts need, as far as anybody has looked.
pub(crate) async fn sealing_versions(pool: &sqlx::PgPool) -> sqlx::Result<Vec<String>> {
    sqlx::query_scalar(
        "SELECT DISTINCT key_version FROM attachment_objects
         WHERE state = 'stored' AND key_version IS NOT NULL",
    )
    .fetch_all(pool)
    .await
}

/// Replaced objects stay in the bucket for some days. This bounds how much more it
/// holds because of that, and keeps uploads away from their limit.
async fn has_room(state: &State, bytes: i64) -> Result<bool> {
    const LITTLE: i64 = 5 << 30;
    let mut db = state.pool().acquire().await?;
    let stored = room::stored(&mut db).await?;
    let quota = crate::administration::limits(state, &mut db)
        .await?
        .quota_bytes;
    let most = if quota > 0 {
        quota / 2
    } else {
        LITTLE.max(stored.used / 2)
    };
    Ok(stored.deleted == 0 || stored.deleted.saturating_add(bytes) <= most)
}

/// Goes on with the parts of finished uploads. It isn't finished while it waits for
/// room, and the parts of an open upload are left for the next time around.
pub(crate) async fn reseal(state: &State, active: &str, until: Instant) -> Result<reseal::Done> {
    let mut done = reseal::Done::default();
    let cursor = reseal::cursor(state, reseal::FILES, active).await;
    let mut after = cursor.map_err(|e| anyhow!(e))?.unwrap_or_default();
    // At least one, so that every turn gets on.
    loop {
        let next = sqlx::query_as::<_, (String, String, i64, i64)>(
            "SELECT o.key, o.record, o.size, o.bytes FROM attachment_objects o
             WHERE o.key > $1 AND o.state = 'stored' AND o.key_version IS DISTINCT FROM $2
                AND NOT EXISTS (SELECT FROM attachment_parts p
                    JOIN attachments a ON a.id = p.attachment_id
                    WHERE p.key = o.key AND a.state = 'open')
             ORDER BY o.key LIMIT 1",
        )
        .bind(&after)
        .bind(active)
        .fetch_optional(state.pool())
        .await?;
        let Some((key, record, size, bytes)) = next else {
            done.finished = true;
            break;
        };
        if !has_room(state, size).await? {
            break;
        }
        let part = Part {
            key: key.clone(),
            record,
            size,
            bytes,
        };
        match again(state, &part, active).await {
            Ok(moved) => done.moved += i64::from(moved),
            // The store or the database doesn't answer. The next run tries it again.
            Err(e @ (Error::Failure(_) | Error::Database(_))) => return Err(e),
            Err(e) => {
                eprintln!("a stored file part can't be sealed again");
                drop(e.into_failure());
                done.failed += 1;
            }
        }
        sqlx::query(
            "INSERT INTO reseal_cursors (sweep, version, last_id) VALUES ($1, $2, $3)
             ON CONFLICT (sweep, version) DO UPDATE SET last_id = excluded.last_id",
        )
        .bind(reseal::FILES)
        .bind(active)
        .bind(&key)
        .execute(state.pool())
        .await?;
        if Instant::now() >= until {
            break;
        }
        after = key;
    }
    Ok(done)
}

/// Seals one part again. False if only its version wasn't noted yet, or if nothing has
/// it any more.
async fn again(state: &State, part: &Part, active: &str) -> Result<bool> {
    let (found, plain) = upload::load_with_version(state, part).await?;
    if found.as_deref() == Some(active) {
        sqlx::query("UPDATE attachment_objects SET key_version = $2 WHERE key = $1")
            .bind(&part.key)
            .bind(active)
            .execute(state.pool())
            .await?;
        return Ok(false);
    }
    let now = state.now();
    // The row comes first, as for an upload, so that no object is ever unknown.
    let key = format!("a/{}{:020x}", new_id(now), rand::random::<u64>());
    sqlx::query(
        "INSERT INTO attachment_objects (key, record, size, state, changed_at)
         VALUES ($1, $2, $3, 'staged', $4)",
    )
    .bind(&key)
    .bind(&part.record)
    .bind(part.size)
    .bind(now)
    .execute(state.pool())
    .await?;
    let sealing = (state.clone(), part.record.clone());
    let sealed = tokio::task::spawn_blocking(move || {
        let (state, record) = sealing;
        let context = Context::file(record);
        let sealed = state.keys().seal_bytes(&context, &plain)?;
        // Nothing replaces the old object that doesn't open to the same bytes.
        let same = state.keys().open_bytes(&context, &sealed)? == plain;
        Ok::<_, aulora_crypto::Error>(same.then_some(sealed))
    });
    let sealed = sealed.await.map_err(anyhow::Error::from)?;
    let sealed = sealed.map_err(anyhow::Error::from)?;
    let sealed = sealed.ok_or_else(|| anyhow!("a file part opened to other bytes"))?;
    let (sha256, bytes) = (Sha256::digest(&sealed).to_vec(), sealed.len() as i64);
    let by = version(&sealed);
    Storage::of(state)?.put(&key, sealed).await?;

    let mut ctx = Ctx::begin(state, None).await?;
    let now = ctx.now;
    // Somebody may be copying the attachment. Nobody writes to this table until the
    // commit, so no copy can still name the old object afterwards. Readers don't wait.
    sqlx::query("SET LOCAL lock_timeout = '3s'")
        .execute(ctx.db())
        .await?;
    sqlx::query("LOCK TABLE attachment_parts IN SHARE ROW EXCLUSIVE MODE")
        .execute(ctx.db())
        .await?;
    sqlx::query(
        "UPDATE attachment_objects SET state = 'stored', sha256 = $2, bytes = $3,
            changed_at = $4, key_version = $5 WHERE key = $1 AND state = 'staged'",
    )
    .bind(&key)
    .bind(sha256)
    .bind(bytes)
    .bind(now)
    .bind(by)
    .execute(ctx.db())
    .await?;
    let moved = sqlx::query("UPDATE attachment_parts SET key = $2 WHERE key = $1")
        .bind(&part.key)
        .bind(&key)
        .execute(ctx.db())
        .await?;
    // The one that no part names now. That is the new one if the file went meanwhile.
    doom(ctx.db(), &[part.key.clone(), key], now).await?;
    ctx.commit().await?;
    Ok(moved.rows_affected() > 0)
}
