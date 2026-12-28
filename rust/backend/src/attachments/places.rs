//! Who may read and add files in each place. The feature that owns a kind of
//! place answers for it, with one line in [`judge`].
use crate::{Ctx, Error, Result, access, board, people};
use access::{Permission, Scope};
use aulora_api::{Code, Id, attachments::Place};
use sqlx::PgConnection;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Want {
    /// Seen in one moment, without a lock.
    Read,
    /// The same for adding a file, in a request that isn't a command.
    Add,
    /// Adding a file inside a command. The answer stays true until it commits.
    Commit,
}

/// How a place is stored.
pub(super) fn columns<'a>(place: &'a Place, uploader: &'a Id) -> (&'static str, Option<&'a str>) {
    match place {
        Place::Own => ("own", None),
        Place::Channel(id) => ("channel", Some(id.as_str())),
        Place::Board(id) => ("board", Some(id.as_str())),
        Place::Profile => ("profile", Some(uploader.as_str())),
        Place::Workspace => ("workspace", None),
    }
}

/// `not_found` for what `user` can't see, and `denied` for what they may not do. Whoever may
/// not read a file never gets `denied`, whatever the reason: it would tell them that there is
/// one with this ID.
pub(super) async fn check(
    db: &mut PgConnection,
    user: &Id,
    uploader: &Id,
    place: &Place,
    want: Want,
    now: i64,
) -> Result<()> {
    match judge(db, user, uploader, place, want, now).await {
        Err(e) if want == Want::Read && e.code() == Code::Denied => Err(Error::not_found()),
        answer => answer,
    }
}

async fn judge(
    db: &mut PgConnection,
    user: &Id,
    uploader: &Id,
    place: &Place,
    want: Want,
    now: i64,
) -> Result<()> {
    match place {
        Place::Channel(id) => {
            let scope = Scope::Channel(id.clone());
            permitted(db, user, Permission::ViewChannel, &scope, want, now).await
        }
        Place::Own if user != uploader => Err(Error::not_found()),
        Place::Own => {
            permitted(
                db,
                user,
                Permission::AttachFiles,
                &Scope::Workspace,
                want,
                now,
            )
            .await
        }
        Place::Board(id) => {
            if want == Want::Commit {
                access::hold(db).await?;
            }
            match want {
                Want::Read => board::may_download(db, user, id, now).await,
                Want::Add | Want::Commit => board::may_upload(db, user, id, now).await,
            }
        }
        Place::Profile | Place::Workspace if want == Want::Read => {
            access::member(db, user, false, now).await.map(drop)
        }
        Place::Profile if user != uploader => Err(Error::denied()),
        Place::Profile => access::member(db, user, true, now).await.map(drop),
        Place::Workspace => {
            let manage = Permission::ManageWorkspace;
            permitted(db, user, manage, &Scope::Workspace, want, now).await
        }
    }
}

/// Reading asks for `see`. Adding asks for `AttachFiles` too.
async fn permitted(
    db: &mut PgConnection,
    user: &Id,
    see: Permission,
    scope: &Scope,
    want: Want,
    now: i64,
) -> Result<()> {
    match want {
        // One's own upload stays readable, also in a timeout or without the right to
        // make another.
        Want::Read if *scope == Scope::Workspace => {
            access::member(db, user, false, now).await?;
        }
        Want::Read => {
            access::allowed(db, user, see, scope, now).await?;
        }
        Want::Add => {
            access::allowed(db, user, see, scope, now).await?;
            access::allowed(db, user, Permission::AttachFiles, scope, now).await?;
        }
        Want::Commit => {
            access::require(db, user, see, scope, now).await?;
            access::allowed(db, user, Permission::AttachFiles, scope, now).await?;
        }
    }
    Ok(())
}

// What the board and profiles keep by themselves, instead of `attach` and `release`.
// Each of these becomes one call into the feature that owns the place.

/// An upload for a place is finished, in the transaction that finishes it. The board
/// notes it with `board::file_uploaded`.
pub(super) async fn finished(ctx: &mut Ctx, place: &Place, file: &Id) -> Result<()> {
    match place {
        Place::Board(id) => board::file_uploaded(ctx, id, file).await,
        _ => Ok(()),
    }
}

/// Whether something shows this file, though `attachment_uses` doesn't know: a card
/// (`board::is_shown`) or a profile. Whoever deletes a file asks. The logo is held like
/// the files of a message.
pub(super) async fn shown(db: &mut PgConnection, place: &Place, file: &Id) -> Result<bool> {
    #[cfg(test)]
    if pretended(db, file).await? {
        return Ok(true);
    }
    match place {
        Place::Board(_) => board::is_shown(db, file).await,
        Place::Profile => people::is_avatar(db, file).await,
        Place::Own | Place::Channel(_) | Place::Workspace => Ok(false),
    }
}

/// Stands in for a feature with a list of its own: the table `test_shown`, if a test
/// has made one.
#[cfg(test)]
async fn pretended(db: &mut PgConnection, file: &Id) -> Result<bool> {
    let made: bool = sqlx::query_scalar("SELECT to_regclass('test_shown') IS NOT NULL")
        .fetch_one(&mut *db)
        .await?;
    if !made {
        return Ok(false);
    }
    let shown = sqlx::query_scalar("SELECT EXISTS (SELECT FROM test_shown WHERE file = $1)")
        .bind(file.as_str())
        .fetch_one(db)
        .await?;
    Ok(shown)
}

/// Nothing does, and it is deleted in this transaction: `board::upload_deleted`.
pub(super) async fn deleted(db: &mut PgConnection, place: &Place, file: &Id) -> Result<()> {
    match place {
        Place::Board(_) => board::upload_deleted(db, file).await,
        _ => Ok(()),
    }
}

/// Takes files that a feature let go of, which needn't wait a day more:
/// `board::released_files`, and then `board::forget_released`.
pub(super) async fn released(db: &mut PgConnection, max: i64) -> Result<Vec<Id>> {
    let files = board::released_files(db, max).await?;
    board::forget_released(db, &files).await?;
    Ok(files)
}
