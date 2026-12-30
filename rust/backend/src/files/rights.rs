//! Who may use a file: the owner, the people it is shared with, and whoever may see
//! the channel it is in. Being a member comes first, for everybody.
use crate::{Error, Result, access, stored_id};
use access::{Permission, Scope};
use aulora_api::{
    Id,
    files::{FilePlace, Person},
};
use sqlx::PgConnection;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Right {
    pub edit: bool,
    /// Rename, move, share, delete.
    pub manage: bool,
    pub deleted: bool,
}

#[derive(Clone, Debug)]
pub(super) struct Details {
    pub owner: Id,
    pub place: FilePlace,
    pub deleted_at: Option<i64>,
}

/// How firmly an answer has to hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hold {
    /// One moment.
    No,
    /// Until this transaction ends, at any isolation.
    Yes,
}

type Row = (String, Option<String>, Option<i64>);

pub(super) async fn details(
    db: &mut PgConnection,
    file: &str,
    hold: Hold,
) -> Result<Option<Details>> {
    const READ: &str = "SELECT owner, channel_id, deleted_at FROM file_details
        WHERE file_id = $1 AND purged_at IS NULL";
    const LOCK: &str = "SELECT owner, channel_id, deleted_at FROM file_details
        WHERE file_id = $1 AND purged_at IS NULL FOR SHARE";
    let sql = if hold == Hold::Yes { LOCK } else { READ };
    let row: Option<Row> = sqlx::query_as(sql).bind(file).fetch_optional(db).await?;
    row.map(|(owner, channel, deleted_at)| {
        let channel = channel.map(stored_id).transpose()?;
        Ok(Details {
            owner: stored_id(owner)?,
            place: channel.map_or(FilePlace::Private, FilePlace::Channel),
            deleted_at,
        })
    })
    .transpose()
}

/// Policy can't change until the transaction ends, and hasn't since its snapshot.
pub(super) async fn hold_policy(db: &mut PgConnection) -> Result<()> {
    access::hold(db).await?;
    sqlx::query("SELECT 1 FROM file_policy FOR SHARE")
        .execute(db)
        .await?;
    Ok(())
}

/// What `user` may do with a file, which can be a deleted one. `not_found` if they may
/// not even know of it. A timeout leaves reading.
pub(super) async fn of(
    db: &mut PgConnection,
    user: &Id,
    file: &str,
    hold: Hold,
    now: i64,
) -> Result<Right> {
    if hold == Hold::Yes {
        hold_policy(db).await?;
    }
    let found = details(db, file, hold).await?;
    let found = found.ok_or_else(Error::not_found)?;
    let member = access::member(db, user, false, now).await;
    member.map_err(hidden)?;
    let active = refusal(access::member(db, user, true, now).await)?.is_some();
    let person: Option<bool> =
        sqlx::query_scalar("SELECT editor FROM file_people WHERE file_id = $1 AND user_id = $2")
            .bind(file)
            .bind(user.as_str())
            .fetch_optional(&mut *db)
            .await?;
    let (mut sees, mut edits, mut manages) = (false, false, false);
    if let FilePlace::Channel(channel) = &found.place {
        let scope = Scope::Channel(channel.clone());
        let see = access::allowed(db, user, Permission::ViewChannel, &scope, now).await;
        if let Some(there) = refusal(see)? {
            sees = true;
            edits = there.has(Permission::AttachFiles) && !there.is_archived();
            manages = there.has(Permission::ManageMessages);
        }
    }
    let owner = found.owner == *user;
    if !owner && !sees && person.is_none() {
        return Err(Error::not_found());
    }
    Ok(Right {
        edit: active && (owner || edits || person == Some(true)),
        manage: active && (owner || manages),
        deleted: found.deleted_at.is_some(),
    })
}

/// A refusal is an answer. Anything else is a failure.
fn refusal<T>(answer: Result<T>) -> Result<Option<T>> {
    match answer {
        Ok(value) => Ok(Some(value)),
        Err(Error::Failure(_)) => Ok(None),
        Err(e) => Err(e),
    }
}

fn hidden(e: Error) -> Error {
    match e {
        Error::Failure(_) => Error::not_found(),
        e => e,
    }
}

/// The same for a file that isn't deleted.
pub(super) async fn reads(
    db: &mut PgConnection,
    user: &Id,
    file: &str,
    hold: Hold,
    now: i64,
) -> Result<Right> {
    let right = of(db, user, file, hold, now).await?;
    if right.deleted {
        return Err(Error::not_found());
    }
    Ok(right)
}

/// Whether a member may still send a file to Drive in the background. A timeout ends
/// by itself, so it doesn't stop a link for good.
pub(super) async fn sends(db: &mut PgConnection, user: &Id, file: &str, now: i64) -> Result<bool> {
    let Some(right) = refusal(reads(db, user, file, Hold::No, now).await)? else {
        return Ok(false);
    };
    if right.edit {
        return Ok(true);
    }
    if access::member(db, user, true, now).await.is_ok() {
        return Ok(false);
    }
    // In a timeout: what would they have?
    let found = details(db, file, Hold::No).await?;
    let found = found.ok_or_else(Error::not_found)?;
    let shared: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM file_people WHERE file_id = $1 AND user_id = $2 AND editor)",
    )
    .bind(file)
    .bind(user.as_str())
    .fetch_one(&mut *db)
    .await?;
    let there = match &found.place {
        FilePlace::Private => false,
        FilePlace::Channel(channel) => {
            let scope = Scope::Channel(channel.clone());
            let see = access::allowed(db, user, Permission::ViewChannel, &scope, now).await;
            refusal(see)?.is_some_and(|m| m.has(Permission::AttachFiles) && !m.is_archived())
        }
    };
    Ok(shared || there)
}

/// Whether somebody may put a file here.
pub(super) async fn accepts(
    db: &mut PgConnection,
    user: &Id,
    place: &FilePlace,
    now: i64,
) -> Result<()> {
    let scope = match place {
        FilePlace::Private => Scope::Workspace,
        FilePlace::Channel(id) => {
            let scope = Scope::Channel(id.clone());
            access::allowed(db, user, Permission::ViewChannel, &scope, now).await?;
            scope
        }
    };
    access::allowed(db, user, Permission::AttachFiles, &scope, now)
        .await
        .map(drop)
}

pub(super) const OTHERS: &str =
    "Somebody has changed meanwhile who can use this file. Look at the list again.";

/// Whether the people of a file, but for its owner, are those that somebody saw. A list that was
/// made of an older one would give access back to whoever has lost it since. For a change, the file
/// has to be locked.
pub(super) async fn are_still(db: &mut PgConnection, file: &str, seen: &[Person]) -> Result<()> {
    let mut now = others(db, file).await?;
    let mut seen = seen.to_vec();
    for all in [&mut now, &mut seen] {
        all.sort_by(|a, b| a.user.as_str().cmp(b.user.as_str()));
    }
    if now == seen {
        Ok(())
    } else {
        Err(Error::conflict(OTHERS))
    }
}

/// Sets everybody but the owner, who always stays an editor. Somebody who has left the workspace
/// may stay on the list, as on a board: they have nothing from it, and otherwise nobody could take
/// anything away from anybody any more.
pub(super) async fn set_people(
    db: &mut PgConnection,
    file: &str,
    owner: &Id,
    people: &[Person],
) -> Result<()> {
    const MOST: usize = 200;
    let mut others: Vec<&Person> = people.iter().filter(|p| p.user != *owner).collect();
    others.sort_by_key(|p| p.user.as_str());
    let names: Vec<&str> = others.iter().map(|p| p.user.as_str()).collect();
    if names.windows(2).any(|pair| pair[0] == pair[1]) || names.len() > MOST {
        return Err(Error::invalid(
            "A file can be shared with up to 200 people, each named once.",
        ));
    }
    let unknown: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM unnest($2::text[]) AS new (id)
            WHERE id NOT IN (SELECT user_id FROM file_people WHERE file_id = $1)
            AND id NOT IN (SELECT m.user_id FROM members m JOIN users u ON u.id = m.user_id
                WHERE u.disabled_at IS NULL))",
    )
    .bind(file)
    .bind(&names)
    .fetch_one(&mut *db)
    .await?;
    if unknown {
        return Err(Error::invalid("One of these people isn't a member."));
    }
    sqlx::query("DELETE FROM file_people WHERE file_id = $1")
        .bind(file)
        .execute(&mut *db)
        .await?;
    let mut editors: Vec<bool> = others.iter().map(|p| p.edit).collect();
    let mut names = names;
    names.push(owner.as_str());
    editors.push(true);
    sqlx::query("INSERT INTO file_people SELECT $1, * FROM unnest($2::text[], $3::boolean[])")
        .bind(file)
        .bind(&names)
        .bind(&editors)
        .execute(db)
        .await?;
    Ok(())
}

/// Files that name the bot, and that the other one can't open. They see those in the channels
/// `seen`. One that is deleted can come back, so it counts, and one that the bot owns doesn't.
pub(crate) async fn closed_to(
    db: &mut PgConnection,
    bot: &Id,
    other: &Id,
    seen: &[Id],
) -> Result<HashSet<Id>> {
    let seen: Vec<&str> = seen.iter().map(Id::as_str).collect();
    sqlx::query_scalar::<_, String>(
        "SELECT p.file_id FROM file_people p JOIN file_details d ON d.file_id = p.file_id
         WHERE p.user_id = $1 AND d.purged_at IS NULL AND d.owner <> $1 AND d.owner <> $2
            AND (d.channel_id IS NULL OR d.channel_id <> ALL($3))
            AND NOT EXISTS (SELECT 1 FROM file_people o
                WHERE o.file_id = p.file_id AND o.user_id = $2)",
    )
    .bind(bot.as_str())
    .bind(other.as_str())
    .bind(seen)
    .fetch_all(db)
    .await?
    .into_iter()
    .map(stored_id)
    .collect()
}

/// Everybody who is named on a file, with its owner.
pub(super) async fn named(db: &mut PgConnection, file: &str) -> Result<Vec<Id>> {
    let people = people(db, file).await?;
    Ok(people.into_iter().map(|person| person.user).collect())
}

/// Who of the readers of a file isn't in the workspace any more.
pub(super) async fn left(db: &mut PgConnection, file: &str) -> Result<Vec<String>> {
    let left = sqlx::query_scalar(
        "SELECT user_id FROM file_people WHERE file_id = $1 AND user_id NOT IN
            (SELECT m.user_id FROM members m JOIN users u ON u.id = m.user_id
                WHERE u.disabled_at IS NULL)",
    );
    Ok(left.bind(file).fetch_all(db).await?)
}

pub(super) async fn people(db: &mut PgConnection, file: &str) -> Result<Vec<Person>> {
    let rows: Vec<(String, bool)> = sqlx::query_as(
        "SELECT user_id, editor FROM file_people WHERE file_id = $1 ORDER BY user_id",
    )
    .bind(file)
    .fetch_all(db)
    .await?;
    rows.into_iter()
        .map(|(user, edit)| {
            Ok(Person {
                user: stored_id(user)?,
                edit,
            })
        })
        .collect()
}

/// The same without its owner, as [`File::people`](aulora_api::files::File::people) has them.
pub(super) async fn others(db: &mut PgConnection, file: &str) -> Result<Vec<Person>> {
    let found = details(db, file, Hold::No).await?;
    let owner = found.ok_or_else(Error::not_found)?.owner;
    let mut all = people(db, file).await?;
    all.retain(|person| person.user != owner);
    Ok(all)
}

/// The streams that list this file: the channel's, or each person's own.
pub(super) async fn shelves(
    db: &mut PgConnection,
    file: &str,
    place: &FilePlace,
) -> Result<Vec<String>> {
    let mut shelves: Vec<String> = people(db, file)
        .await?
        .into_iter()
        .map(|person| format!("files:user:{}", person.user))
        .collect();
    if let FilePlace::Channel(channel) = place {
        shelves.push(format!("files:channel:{channel}"));
    }
    shelves.sort();
    Ok(shelves)
}
