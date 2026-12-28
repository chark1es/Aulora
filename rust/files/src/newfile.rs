//! The policy rows of a commit: authorization, and the rows of any new file.

use crate::{Actor, Command, Error, Files, NewFile, ObjectStore, auth::Allowed};
use sqlx::PgConnection;

impl<S: ObjectStore> Files<S> {
    /// Authorize, locking policy rows, and add the rows of any new file.
    pub(crate) async fn policy_rows(
        &self,
        db: &mut PgConnection,
        actor: &Actor,
        command: &Command,
        fresh: bool,
    ) -> Result<Allowed, Error> {
        if let (Command::Create(c), true) = (command, fresh) {
            let workspace = self.host.live(db, actor, true).await?;
            // Over an existing file the answer is by grant alone, whatever else
            // is wrong, so that it does not depend on the save ID having a receipt.
            if taken(db, &c.file).await? {
                self.editor(db, actor, &c.file, true).await?;
            }
            let new = NewFile {
                workspace: &workspace,
                file: &c.file,
                name: &c.name,
                format: c.format,
                access: &c.access,
            };
            self.host.add(db, actor, new).await?;
            return Ok(Allowed {
                workspace,
                format: c.format,
            });
        }
        let access = self.editor(db, actor, command.file(), true).await?;
        if let (Some(fork), true) = (command.fork(), fresh) {
            let new = NewFile {
                workspace: &access.workspace,
                file: &fork.file,
                name: &fork.name,
                format: access.format,
                access: &fork.access,
            };
            self.host.add(db, actor, new).await?;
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
