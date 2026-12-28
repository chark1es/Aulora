//! What the log needs from the server around it: who may use a file, and who is
//! told that it changed. The log asks in its own transactions, so an answer
//! holds until the commit and the host's rows commit with a revision.

use crate::{Actor, Error, Format, Member, Step};
use sqlx::PgConnection;

/// What an actor may do with a file they can read.
#[derive(Clone, Debug)]
pub struct Access {
    pub workspace: String,
    pub editor: bool,
}

/// A file about to be added, by a create, an import or "keep both".
pub struct NewFile<'a> {
    pub workspace: &'a str,
    pub file: &'a str,
    pub name: &'a str,
    pub format: Format,
    /// The confirmed readers and editors. A host may have names for whole groups.
    pub access: &'a [Member],
}

/// One entry of a file's log.
#[derive(Clone, Copy, Debug)]
pub struct Change<'a> {
    pub workspace: &'a str,
    pub file: &'a str,
    /// `created`, `head`, `conflict` or `resolved`.
    pub kind: &'static str,
    pub revision: i64,
    pub conflict: Option<i64>,
}

/// **Locks.** With `lock`, the answer must stay true until the transaction ends.
/// The log runs at `SERIALIZABLE`, whose snapshot is older than any wait for a
/// lock. So lock rows that every change of the policy updates: then a change that
/// committed meanwhile fails this transaction, and it starts again.
///
/// **Refusals.** Answer [`Error::Denied`] alike for what is missing and what is
/// hidden.
pub trait Host: Send + Sync + 'static {
    /// The workspace of a live member, and of a live session if the actor has one.
    fn live<'a>(
        &'a self,
        db: &'a mut PgConnection,
        actor: &'a Actor,
        lock: bool,
    ) -> Step<'a, String>;

    /// The same, and that the actor reads the file.
    fn access<'a>(
        &'a self,
        db: &'a mut PgConnection,
        actor: &'a Actor,
        file: &'a str,
        lock: bool,
    ) -> Step<'a, Access>;

    /// Add the row in `files` and whatever says who may use it. Every complaint
    /// about the access list comes before the row, and an ID that is taken is
    /// `Denied`, so that no answer says whether it is.
    fn add<'a>(
        &'a self,
        db: &'a mut PgConnection,
        actor: &'a Actor,
        new: NewFile<'a>,
    ) -> Step<'a, ()>;

    /// Who reads and edits a file, as text. Two audiences never read alike. Sync
    /// waits for a person when it changes.
    fn audience<'a>(&'a self, db: &'a mut PgConnection, file: &'a str) -> Step<'a, String>;

    /// Whether a member may read a file now.
    fn reads<'a>(
        &'a self,
        db: &'a mut PgConnection,
        file: &'a str,
        member: &'a str,
    ) -> Step<'a, bool>;

    /// Whether a member may edit a file now, and so send it to Drive.
    fn edits<'a>(
        &'a self,
        db: &'a mut PgConnection,
        file: &'a str,
        member: &'a str,
    ) -> Step<'a, bool>;

    /// Whether a member may have this file go to Drive from where it is, for everybody who
    /// has it there. The place may not change until the transaction ends. Ask before
    /// taking any lock of sync's.
    fn agrees<'a>(
        &'a self,
        db: &'a mut PgConnection,
        file: &'a str,
        member: &'a str,
    ) -> Step<'a, bool>;

    /// Whether a member may say what becomes of a file as a whole, such as ending its
    /// link to Drive. Whoever doesn't know who that is lets nobody.
    fn manages<'a>(
        &'a self,
        db: &'a mut PgConnection,
        file: &'a str,
        member: &'a str,
    ) -> Step<'a, bool> {
        let _ = (db, file, member);
        Box::pin(async { Ok(false) })
    }

    /// This many bytes are about to be reserved, in this transaction. Answer
    /// [`Error::Full`], in words for people, if there is no room for them. For a limit, update a row that
    /// every other reservation updates too, or two at once can pass it together.
    fn reserve<'a>(&'a self, db: &'a mut PgConnection, bytes: i64) -> Step<'a, ()> {
        let _ = (db, bytes);
        Box::pin(async { Ok(()) })
    }

    /// Seal a file's name that the log or sync stores outside `files`.
    fn seal(&self, name: &str) -> Result<String, Error> {
        Ok(name.to_owned())
    }

    fn open(&self, sealed: &str) -> Result<String, Error> {
        Ok(sealed.to_owned())
    }

    /// Runs in the transaction that changes the log, after the log's own rows.
    fn announce<'a>(&'a self, db: &'a mut PgConnection, change: Change<'a>) -> Step<'a, ()> {
        let _ = (db, change);
        Box::pin(async { Ok(()) })
    }
}
