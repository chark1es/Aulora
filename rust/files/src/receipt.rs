//! Save receipts: claimed first by a commit, and read by replays.

use crate::{Actor, Command, Error, Files, ObjectStore, newfile::taken, payload::Content, tx};
use sqlx::{AssertSqlSafe, PgConnection};

/// What a command committed. A replay returns the same one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    /// The revision this command appended.
    pub revision: i64,
    /// The head after it. A different value means the save became a sibling.
    pub head: i64,
    /// The branch opened, extended or resolved.
    pub conflict: Option<i64>,
    /// The file and revision that "keep both" created.
    pub fork: Option<(String, i64)>,
}

impl Receipt {
    pub fn is_sibling(&self) -> bool {
        self.revision != self.head
    }
}

pub(crate) struct Prior {
    pub payload: Vec<u8>,
    pub done: Option<Receipt>,
}

type Stored = (
    Vec<u8>,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<String>,
    Option<i64>,
);
const STORED: &str = "payload,revision_id,head_id,conflict_id,fork_file,fork_revision";

fn prior((payload, revision, head, conflict, fork_file, fork_revision): Stored) -> Prior {
    let done = revision.zip(head).map(|(revision, head)| Receipt {
        revision,
        head,
        conflict,
        fork: fork_file.zip(fork_revision),
    });
    Prior { payload, done }
}

/// Insert the receipt, or lock and return the one there. Waits for another
/// transaction that holds the same save ID.
pub(crate) async fn claim(
    db: &mut PgConnection,
    command: &Command,
    payload: &[u8],
    now: i64,
) -> Result<Prior, Error> {
    let stored = sqlx::query_as::<_, Stored>(AssertSqlSafe(format!(
        "INSERT INTO file_receipts(file_id,save_id,payload,created_at) VALUES ($1,$2,$3,$4)
         ON CONFLICT (file_id,save_id) DO UPDATE SET save_id=excluded.save_id
         RETURNING {STORED}"
    )))
    .bind(command.file())
    .bind(command.save())
    .bind(payload)
    .bind(now)
    .fetch_one(db)
    .await?;
    Ok(prior(stored))
}

pub(crate) async fn record(
    db: &mut PgConnection,
    command: &Command,
    receipt: &Receipt,
) -> Result<(), Error> {
    let (fork_file, fork_revision) = receipt.fork.clone().unzip();
    sqlx::query(
        "UPDATE file_receipts SET revision_id=$3, head_id=$4, conflict_id=$5, fork_file=$6,
         fork_revision=$7 WHERE file_id=$1 AND save_id=$2",
    )
    .bind(command.file())
    .bind(command.save())
    .bind(receipt.revision)
    .bind(receipt.head)
    .bind(receipt.conflict)
    .bind(fork_file)
    .bind(fork_revision)
    .execute(db)
    .await?;
    Ok(())
}

impl<S: ObjectStore> Files<S> {
    /// Who may ask about a command's receipt. Decided before the receipt is read,
    /// so the answer cannot depend on whether there is one.
    async fn may_replay(
        &self,
        db: &mut PgConnection,
        actor: &Actor,
        command: &Command,
    ) -> Result<(), Error> {
        if let Command::Create(_) = command {
            self.host.live(db, actor, false).await?;
            // A free ID has no receipts, and is this caller's to create.
            if !taken(db, command.file()).await? {
                return Ok(());
            }
        }
        self.editor(db, actor, command.file(), false).await?;
        Ok(())
    }

    /// The stored result, for an authorized repeat of the same command.
    pub async fn replay(
        &self,
        actor: &Actor,
        command: &Command,
        content: Option<&[u8]>,
    ) -> Result<Option<Receipt>, Error> {
        command.validate()?;
        let mut db = tx::snapshot(&self.pool).await?;
        self.may_replay(&mut db, actor, command).await?;
        let stored = sqlx::query_as::<_, Stored>(AssertSqlSafe(format!(
            "SELECT {STORED} FROM file_receipts WHERE file_id=$1 AND save_id=$2"
        )))
        .bind(command.file())
        .bind(command.save())
        .fetch_optional(&mut *db)
        .await?;
        let Some(found) = stored.map(prior) else {
            return Ok(None);
        };
        let content = content.map(|b| (self.digests.content(b), b.len() as i64));
        let content: Content = content.as_ref().map(|(d, length)| (&d[..], *length));
        if !command.is_payload(&self.digests, &found.payload, actor, content) {
            return Err(Error::Reused);
        }
        Ok(found.done)
    }
}
