//! The conflicted copy: the file, its link, and who may see it.

use crate::Error;
use aulora_files::Host;
use sqlx::PgConnection;

/// The one conflicted copy of a link.
#[derive(Clone, Debug)]
pub(crate) struct Copy {
    pub drive_file: String,
    pub name: String,
    pub revision: i64,
    pub created: bool,
    pub link: Option<String>,
}

pub(crate) async fn find_copy(
    host: &dyn Host,
    db: &mut PgConnection,
    link: &str,
) -> Result<Option<Copy>, Error> {
    let row = sqlx::query_as::<_, (String, String, i64, Option<i64>, Option<String>)>(
        "SELECT drive_file,name,revision,created_at,copy_link FROM drive_copies WHERE link_id=$1",
    )
    .bind(link)
    .fetch_optional(db)
    .await?;
    let Some((drive_file, name, revision, created, link)) = row else {
        return Ok(None);
    };
    Ok(Some(Copy {
        drive_file,
        name: host.open(&name)?,
        revision,
        created: created.is_some(),
        link,
    }))
}

pub(crate) async fn journal_copy(
    host: &dyn Host,
    db: &mut PgConnection,
    link: &str,
    copy: &Copy,
) -> Result<(), Error> {
    sqlx::query("INSERT INTO drive_copies(link_id,drive_file,name,revision) VALUES ($1,$2,$3,$4)")
        .bind(link)
        .bind(&copy.drive_file)
        .bind(host.seal(&copy.name)?)
        .bind(copy.revision)
        .execute(db)
        .await?;
    Ok(())
}

/// When to give the copy the name that says that its conflict is over, or that there is no need.
pub(crate) async fn name_later(
    db: &mut PgConnection,
    link: &str,
    at: Option<i64>,
) -> Result<(), Error> {
    sqlx::query("UPDATE drive_copies SET name_at=$2 WHERE link_id=$1")
        .bind(link)
        .bind(at)
        .execute(db)
        .await?;
    Ok(())
}

pub(crate) async fn is_unnamed(db: &mut PgConnection, link: &str) -> Result<bool, Error> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM drive_copies WHERE link_id=$1 AND name_at IS NOT NULL)",
    )
    .bind(link)
    .fetch_one(db)
    .await?)
}

/// The links whose copy should be given its last name by now, and that have no job which will.
pub(crate) async fn to_name(db: &mut PgConnection, now: i64) -> Result<Vec<String>, Error> {
    Ok(sqlx::query_scalar(
        "SELECT c.link_id FROM drive_copies c JOIN drive_links l ON l.id=c.link_id
           JOIN drive_grants g ON g.id=l.grant_id
         WHERE c.name_at<=$1 AND NOT g.revoked AND l.ended_at IS NULL
         AND NOT EXISTS (SELECT FROM drive_jobs j WHERE j.link_id=c.link_id
           AND j.kind='deliver' AND j.state<>'done') ORDER BY 1",
    )
    .bind(now)
    .fetch_all(db)
    .await?)
}

/// Drive has the copy, private to the holder.
pub(crate) async fn mark_created(db: &mut PgConnection, link: &str, at: i64) -> Result<(), Error> {
    sqlx::query("UPDATE drive_copies SET created_at=coalesce(created_at,$2) WHERE link_id=$1")
        .bind(link)
        .bind(at)
        .execute(db)
        .await?;
    Ok(())
}

pub(crate) async fn set_copy_link(
    db: &mut PgConnection,
    link: &str,
    copy_link: &str,
) -> Result<(), Error> {
    sqlx::query("UPDATE drive_copies SET copy_link=$2, look_at=0 WHERE link_id=$1")
        .bind(link)
        .bind(copy_link)
        .execute(db)
        .await?;
    Ok(())
}

/// The copy could not even become a link: nobody but the holder ever sees it.
pub(crate) async fn withhold(db: &mut PgConnection, link: &str, why: &str) -> Result<(), Error> {
    sqlx::query("UPDATE drive_copies SET withheld=$2 WHERE link_id=$1")
        .bind(link)
        .bind(why)
        .execute(db)
        .await?;
    Ok(())
}

/// Something changed on these files: whoever may see their copies is looked at
/// again, before anything else is sent there. Either of two drains may come upon a
/// copy from another side, so the rows are locked in one order. The caller has
/// locked the links.
pub(crate) async fn look_at_copies(
    db: &mut PgConnection,
    links: &[String],
    now: i64,
) -> Result<(), Error> {
    sqlx::query(
        "WITH known AS (SELECT link_id FROM drive_copies
           WHERE link_id=ANY($1) OR copy_link=ANY($1) ORDER BY link_id FOR UPDATE)
         UPDATE drive_copies c SET look_at=least(c.look_at,$2), stirred=c.stirred+1
         FROM known WHERE c.link_id=known.link_id",
    )
    .bind(links)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

/// Whether who may see this copy has to be looked at before anything is sent to it:
/// something changed, or the last look came to nothing. Waits for a page that is
/// being committed. In the fence, a later one waits for the send to be on record.
pub(crate) async fn access_due(
    db: &mut PgConnection,
    copy_link: &str,
    now: i64,
) -> Result<bool, Error> {
    let due = sqlx::query_scalar::<_, bool>(
        "SELECT look_at<=$2 OR tries>0 FROM drive_copies WHERE copy_link=$1 FOR SHARE",
    )
    .bind(copy_link)
    .bind(now)
    .fetch_optional(db)
    .await?;
    Ok(due.unwrap_or(false))
}

/// The changes seen so far, and the looks in a row that failed.
pub(crate) async fn look_of(db: &mut PgConnection, copy_link: &str) -> Result<(i64, i32), Error> {
    Ok(
        sqlx::query_as("SELECT stirred,tries FROM drive_copies WHERE copy_link=$1")
            .bind(copy_link)
            .fetch_one(db)
            .await?,
    )
}

/// What a look at a copy's access found.
pub(crate) struct Looked<'a> {
    /// Why the copy is not delivered, if it is not.
    pub withheld: Option<&'a str>,
    /// When to look again.
    pub next: i64,
    /// The changes seen when it began. After another one it is out of date, and
    /// the next look is due at once.
    pub stirred: i64,
}

pub(crate) async fn record_look(
    db: &mut PgConnection,
    copy_link: &str,
    looked: Looked<'_>,
    now: i64,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_copies SET withheld=$2, look_at=CASE WHEN stirred=$4 THEN $3 ELSE $5 END,
           tries=CASE WHEN $2::text IS NULL THEN 0 ELSE tries END WHERE copy_link=$1",
    )
    .bind(copy_link)
    .bind(looked.withheld)
    .bind(looked.next)
    .bind(looked.stirred)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

/// The copies whose access is due for a look, and when. A disconnected grant can
/// change nothing, and an ended link leaves its copy as it is.
pub(crate) async fn to_share(db: &mut PgConnection) -> Result<Vec<(String, i64)>, Error> {
    Ok(sqlx::query_as(
        "SELECT c.copy_link, c.look_at FROM drive_copies c JOIN drive_links l ON l.id=c.copy_link
           JOIN drive_grants g ON g.id=l.grant_id
         WHERE NOT g.revoked AND l.ended_at IS NULL
         AND NOT EXISTS (SELECT FROM drive_jobs j WHERE j.link_id=c.copy_link
           AND j.kind='share' AND j.state='queued') ORDER BY 1",
    )
    .fetch_all(db)
    .await?)
}

/// The permissions Aulora made on a copy and has not removed: the ID, if its
/// answer came, and the access.
pub(crate) async fn copy_grants(
    db: &mut PgConnection,
    file: &str,
) -> Result<Vec<(i64, Option<String>, String)>, Error> {
    Ok(sqlx::query_as(
        "SELECT id,permission,access FROM drive_copy_grants
         WHERE drive_file=$1 AND removed_at IS NULL ORDER BY id",
    )
    .bind(file)
    .fetch_all(db)
    .await?)
}

/// Journal a permission before it is asked for.
pub(crate) async fn intend_grant(
    db: &mut PgConnection,
    file: &str,
    access: &str,
    at: i64,
) -> Result<i64, Error> {
    Ok(sqlx::query_scalar(
        "INSERT INTO drive_copy_grants(drive_file,access,at) VALUES ($1,$2,$3) RETURNING id",
    )
    .bind(file)
    .bind(access)
    .bind(at)
    .fetch_one(db)
    .await?)
}

pub(crate) async fn name_grant(
    db: &mut PgConnection,
    id: i64,
    permission: &str,
) -> Result<(), Error> {
    sqlx::query("UPDATE drive_copy_grants SET permission=$2 WHERE id=$1")
        .bind(id)
        .bind(permission)
        .execute(db)
        .await?;
    Ok(())
}

/// A permission is gone from Drive.
pub(crate) async fn end_grants(
    db: &mut PgConnection,
    file: &str,
    permission: &str,
    at: i64,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_copy_grants SET removed_at=$3
         WHERE drive_file=$1 AND permission=$2 AND removed_at IS NULL",
    )
    .bind(file)
    .bind(permission)
    .bind(at)
    .execute(db)
    .await?;
    Ok(())
}

/// A look begins. If it comes to nothing, the next one starts at `at`.
pub(crate) async fn begin_look(
    db: &mut PgConnection,
    copy_link: &str,
    at: i64,
) -> Result<(), Error> {
    sqlx::query("UPDATE drive_copies SET look_at=$2, tries=tries+1 WHERE copy_link=$1")
        .bind(copy_link)
        .bind(at)
        .execute(db)
        .await?;
    Ok(())
}

/// Drive refused to make it.
pub(crate) async fn end_grant(db: &mut PgConnection, id: i64, at: i64) -> Result<(), Error> {
    sqlx::query("UPDATE drive_copy_grants SET removed_at=$2 WHERE id=$1")
        .bind(id)
        .bind(at)
        .execute(db)
        .await?;
    Ok(())
}
