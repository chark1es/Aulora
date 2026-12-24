//! The policy rows of a commit: authorization, and the rows of any new file.

use crate::{Actor, Command, Error, Files, Format, Member, ObjectStore, auth::Access};
use sqlx::PgConnection;
use std::collections::HashSet;

/// A file about to be added.
struct NewFile<'a> {
    workspace: &'a str,
    file: &'a str,
    name: &'a str,
    format: Format,
    access: &'a [Member],
}

impl<S: ObjectStore> Files<S> {
    /// Authorize, locking policy rows, and add the rows of any new file.
    pub(crate) async fn policy_rows(
        &self,
        db: &mut PgConnection,
        actor: &Actor,
        command: &Command,
        fresh: bool,
    ) -> Result<Access, Error> {
        if let (Command::Create(c), true) = (command, fresh) {
            let workspace = actor.live(db, true).await?;
            // Over an existing file the answer is by grant alone, whatever else
            // is wrong, so that it does not depend on the save ID having a receipt.
            if taken(db, &c.file).await? {
                actor.editor(db, &c.file, true).await?;
            }
            let new = NewFile {
                workspace: &workspace,
                file: &c.file,
                name: &c.name,
                format: c.format,
                access: &c.access,
            };
            add_file(db, actor, &new).await?;
            return Ok(Access {
                workspace,
                format: c.format,
                editor: true,
            });
        }
        let access = actor.editor(db, command.file(), true).await?;
        if let (Some(fork), true) = (command.fork(), fresh) {
            let new = NewFile {
                workspace: &access.workspace,
                file: &fork.file,
                name: &fork.name,
                format: access.format,
                access: &fork.access,
            };
            add_file(db, actor, &new).await?;
        }
        Ok(access)
    }
}

pub(crate) async fn taken(db: &mut PgConnection, file: &str) -> Result<bool, Error> {
    let found = sqlx::query("SELECT 1 FROM files WHERE id=$1")
        .bind(file)
        .fetch_optional(db)
        .await?;
    Ok(found.is_some())
}

/// Every complaint about the access list comes before the file row, so that no
/// answer depends on whether the ID is taken.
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

async fn add_file(db: &mut PgConnection, actor: &Actor, new: &NewFile<'_>) -> Result<(), Error> {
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
