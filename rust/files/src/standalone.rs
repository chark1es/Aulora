//! The log on its own: a host over the benchmark server's members and sessions,
//! with a list of grants for each file. The tests run on it.

use crate::{Access, Actor, Error, Host, NewFile, Step, tx};
use sha2::{Digest, Sha256};
use sqlx::{AssertSqlSafe, PgConnection, PgPool};
use std::collections::HashSet;

const EPOCH: &str = "floor(extract(epoch FROM expires))::bigint";

/// Apply the server's tables, the log's and this host's, once.
pub async fn migrate(pool: &PgPool) -> Result<(), Error> {
    aulora_server::migrate(pool)
        .await
        .map_err(|e| Error::Migrate(e.to_string()))?;
    let mut tx = tx::read_committed(pool).await?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('aulora-files-schema'))")
        .execute(&mut *tx)
        .await?;
    let applied = sqlx::query_scalar::<_, bool>("SELECT to_regclass('file_receipts') IS NOT NULL")
        .fetch_one(&mut *tx)
        .await?;
    if !applied {
        let own = include_str!("../migrations/standalone.sql");
        for sql in [crate::SCHEMA, crate::ANY_FILE, own] {
            sqlx::raw_sql(sql).execute(&mut *tx).await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

impl Actor {
    pub async fn authenticate(pool: &PgPool, token: &str) -> Result<Self, Error> {
        let token_hash = Sha256::digest(token).to_vec();
        let row = sqlx::query_as::<_, (String, i64)>(AssertSqlSafe(format!(
            "SELECT s.member, {EPOCH} FROM sessions s JOIN members m ON m.name=s.member
             WHERE token_hash=$1 AND s.revoked_at IS NULL AND m.revoked_at IS NULL
             AND expires>clock_timestamp()"
        )))
        .bind(&token_hash)
        .fetch_optional(pool)
        .await?;
        let (member, epoch) = row.ok_or(Error::Denied)?;
        Ok(Self::new(member, token_hash, epoch))
    }
}

/// An administrator's primitive, like the server's `revoke_access`.
pub async fn revoke_grant(pool: &PgPool, file: &str, member: &str) -> Result<(), Error> {
    let revoked = sqlx::query(
        "UPDATE file_grants SET revoked_at=clock_timestamp() WHERE file_id=$1 AND member=$2",
    )
    .bind(file)
    .bind(member)
    .execute(pool)
    .await?;
    // A typo must not read as a successful revocation.
    if revoked.rows_affected() == 0 {
        return Err(Error::Denied);
    }
    Ok(())
}

pub struct Standalone;

/// Locks sessions, then members, when `lock` is set.
async fn live(db: &mut PgConnection, actor: &Actor, lock: bool) -> Result<String, Error> {
    let share = if lock { " FOR SHARE" } else { "" };
    if !actor.credential().is_empty() {
        sqlx::query(AssertSqlSafe(format!(
            "SELECT 1 FROM sessions WHERE token_hash=$1 AND member=$2 AND revoked_at IS NULL
             AND expires>clock_timestamp() AND {EPOCH}=$3{share}"
        )))
        .bind(actor.credential())
        .bind(&actor.member)
        .bind(actor.epoch)
        .fetch_optional(&mut *db)
        .await?
        .ok_or(Error::Denied)?;
    }
    sqlx::query_scalar(AssertSqlSafe(format!(
        "SELECT workspace FROM members WHERE name=$1 AND revoked_at IS NULL{share}"
    )))
    .bind(&actor.member)
    .fetch_optional(db)
    .await?
    .ok_or(Error::Denied)
}

/// Any grant reads. A missing file and a missing grant look the same.
async fn access(
    db: &mut PgConnection,
    actor: &Actor,
    file: &str,
    lock: bool,
) -> Result<Access, Error> {
    let workspace = live(db, actor, lock).await?;
    let share = if lock { " FOR SHARE OF g" } else { "" };
    let editor = sqlx::query_scalar::<_, bool>(AssertSqlSafe(format!(
        "SELECT g.editor FROM file_grants g JOIN files f ON f.id=g.file_id
         WHERE g.file_id=$1 AND g.member=$2 AND f.workspace=$3 AND g.revoked_at IS NULL{share}"
    )))
    .bind(file)
    .bind(&actor.member)
    .bind(&workspace)
    .fetch_optional(db)
    .await?
    .ok_or(Error::Denied)?;
    Ok(Access { workspace, editor })
}

async fn check_access(
    db: &mut PgConnection,
    actor: &Actor,
    new: &NewFile<'_>,
) -> Result<(), Error> {
    if !new
        .access
        .iter()
        .any(|m| m.editor && m.member == actor.member)
    {
        return Err(Error::Invalid("access must keep you as an editor"));
    }
    let names: Vec<&str> = new.access.iter().map(|m| m.member.as_str()).collect();
    let distinct: HashSet<&&str> = names.iter().collect();
    let known = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM members
         WHERE name=ANY($1) AND workspace=$2 AND revoked_at IS NULL",
    )
    .bind(&names)
    .bind(new.workspace)
    .fetch_one(db)
    .await?;
    if distinct.len() != names.len() || known != names.len() as i64 {
        return Err(Error::Invalid("unknown or repeated member"));
    }
    Ok(())
}

async fn add(db: &mut PgConnection, actor: &Actor, new: &NewFile<'_>) -> Result<(), Error> {
    check_access(db, actor, new).await?;
    let added = sqlx::query("INSERT INTO files VALUES ($1,$2,$3,$4) ON CONFLICT (id) DO NOTHING")
        .bind(new.file)
        .bind(new.workspace)
        .bind(new.name)
        .bind(new.format.as_str())
        .execute(&mut *db)
        .await?;
    // Someone else's ID is not confirmed to exist.
    if added.rows_affected() == 0 {
        return Err(Error::Denied);
    }
    for member in new.access {
        sqlx::query("INSERT INTO file_grants(file_id,member,editor) VALUES ($1,$2,$3)")
            .bind(new.file)
            .bind(&member.member)
            .bind(member.editor)
            .execute(&mut *db)
            .await?;
    }
    Ok(())
}

/// The same for a member without a session: live, in the file's workspace, and with a
/// grant that still stands.
async fn granted(
    db: &mut PgConnection,
    file: &str,
    member: &str,
    editor: bool,
) -> Result<bool, Error> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM file_grants g JOIN members m ON m.name=g.member
         JOIN files f ON f.id=g.file_id AND f.workspace=m.workspace
         WHERE g.file_id=$1 AND g.member=$2 AND (g.editor OR NOT $3) AND g.revoked_at IS NULL
         AND m.revoked_at IS NULL)",
    )
    .bind(file)
    .bind(member)
    .bind(editor)
    .fetch_one(db)
    .await?)
}

impl Host for Standalone {
    fn live<'a>(
        &'a self,
        db: &'a mut PgConnection,
        actor: &'a Actor,
        lock: bool,
    ) -> Step<'a, String> {
        Box::pin(live(db, actor, lock))
    }

    fn access<'a>(
        &'a self,
        db: &'a mut PgConnection,
        actor: &'a Actor,
        file: &'a str,
        lock: bool,
    ) -> Step<'a, Access> {
        Box::pin(access(db, actor, file, lock))
    }

    fn add<'a>(
        &'a self,
        db: &'a mut PgConnection,
        actor: &'a Actor,
        new: NewFile<'a>,
    ) -> Step<'a, ()> {
        Box::pin(async move { add(db, actor, &new).await })
    }

    fn audience<'a>(&'a self, db: &'a mut PgConnection, file: &'a str) -> Step<'a, String> {
        Box::pin(async move {
            Ok(sqlx::query_scalar(
                "SELECT coalesce(json_agg(json_build_array(member, editor) ORDER BY member)::text,
                   '[]') FROM file_grants WHERE file_id=$1 AND revoked_at IS NULL",
            )
            .bind(file)
            .fetch_one(db)
            .await?)
        })
    }

    fn reads<'a>(
        &'a self,
        db: &'a mut PgConnection,
        file: &'a str,
        member: &'a str,
    ) -> Step<'a, bool> {
        Box::pin(granted(db, file, member, false))
    }

    fn edits<'a>(
        &'a self,
        db: &'a mut PgConnection,
        file: &'a str,
        member: &'a str,
    ) -> Step<'a, bool> {
        Box::pin(granted(db, file, member, true))
    }

    /// A file is in no place here: only its list of people counts.
    fn agrees<'a>(&'a self, _: &'a mut PgConnection, _: &'a str, _: &'a str) -> Step<'a, bool> {
        Box::pin(async { Ok(true) })
    }
}
