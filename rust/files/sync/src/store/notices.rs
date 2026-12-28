//! What people are told, whom it was meant for, and what came of it.

use crate::Error;
use aulora_files::Host;
use sqlx::PgConnection;

/// Something recovered or lost that no notice has mentioned yet.
#[derive(Clone, Debug)]
pub(crate) struct Item {
    pub id: String,
    pub link: String,
    /// What it is told with: a push, a branch of the link's own, or itself.
    pub subject: String,
    pub operation: Option<String>,
    pub line: String,
    /// The Drive author of a recovered revision, if Drive names one.
    pub author: Option<String>,
}

type ItemRow = (
    String,
    String,
    String,
    Option<String>,
    String,
    Option<String>,
);

/// Captures and gaps that nobody has been told of. Those of a push wait until its
/// inspection is over, so that one notice has them all.
pub(crate) async fn untold(db: &mut PgConnection) -> Result<Vec<Item>, Error> {
    let rows = sqlx::query_as::<_, ItemRow>(
        "WITH items AS (
           SELECT 'capture:'||c.link_id||':'||c.revision_id AS id, c.link_id,
             c.branch AS subject, p.operation,
             'Recovered a version that was replaced in Drive: '||c.revision_id AS line,
             c.last_user AS author, c.captured AS ord
           FROM drive_captures c LEFT JOIN drive_pushes p ON p.operation=c.branch
           UNION ALL
           SELECT 'gap:'||g.id, g.link_id,
             coalesce(g.operation, c.branch, 'gap:'||g.id), g.operation, g.reason||' '||g.detail,
             NULL, 0
           FROM drive_gaps g LEFT JOIN drive_captures c
             ON c.link_id=g.link_id AND c.revision_id=g.revision_id
           -- Somebody was told once that these are only in Drive from then on.
           WHERE g.detail<>'pin-reserve')
         SELECT i.id, i.link_id, i.subject, i.operation, i.line, i.author FROM items i
         WHERE NOT EXISTS (SELECT FROM drive_notice_items n WHERE n.item=i.id)
         AND NOT EXISTS (SELECT FROM drive_owed o WHERE o.link_id=i.link_id
           AND o.closed_at IS NULL AND ((o.kind='interval' AND o.subject=i.operation)
             OR (o.kind='inspection' AND split_part(o.subject,' ',1) IN
               (SELECT s.id FROM drive_sessions s WHERE s.operation=i.operation))))
         ORDER BY i.link_id, i.subject, i.ord, i.id",
    )
    .fetch_all(db)
    .await?;
    let item = |(id, link, subject, operation, line, author)| Item {
        id,
        link,
        subject,
        operation,
        line,
        author,
    };
    Ok(rows.into_iter().map(item).collect())
}

/// Mark an item as told in this notice. False if another worker was first.
pub(crate) async fn told(db: &mut PgConnection, notice: i64, item: &str) -> Result<bool, Error> {
    let added = sqlx::query("INSERT INTO drive_notice_items VALUES ($1,$2) ON CONFLICT DO NOTHING")
        .bind(item)
        .bind(notice)
        .execute(db)
        .await?;
    Ok(added.rows_affected() == 1)
}

/// The notice on a subject, made if there is none.
pub(crate) async fn notice(
    db: &mut PgConnection,
    link: &str,
    kind: &str,
    subject: &str,
    at: i64,
) -> Result<i64, Error> {
    Ok(sqlx::query_scalar(
        "INSERT INTO drive_notices AS n (link_id,kind,subject,at) VALUES ($1,$2,$3,$4)
         ON CONFLICT (link_id,kind,subject) DO UPDATE SET at=n.at RETURNING id",
    )
    .bind(link)
    .bind(kind)
    .bind(subject)
    .bind(at)
    .fetch_one(db)
    .await?)
}

/// Add lines to a notice. Whoever has it already gets it once more, in place of
/// what they have.
pub(crate) async fn add_lines(
    db: &mut PgConnection,
    notice: i64,
    lines: &[String],
) -> Result<(), Error> {
    let lines = serde_json::Value::from(lines).to_string();
    sqlx::query(
        "UPDATE drive_notices SET version=version+1, lines=(lines::jsonb||$2::jsonb)::text
         WHERE id=$1",
    )
    .bind(notice)
    .bind(lines)
    .execute(db)
    .await?;
    Ok(())
}

/// Replace what a notice says, if it says something else by now.
pub(crate) async fn say(db: &mut PgConnection, notice: i64, lines: &[String]) -> Result<(), Error> {
    let lines = serde_json::Value::from(lines).to_string();
    sqlx::query("UPDATE drive_notices SET version=version+1, lines=$2 WHERE id=$1 AND lines<>$2")
        .bind(notice)
        .bind(lines)
        .execute(db)
        .await?;
    Ok(())
}

/// Whether a member may still read the file and so be told about it.
pub(crate) async fn may_read(
    host: &dyn Host,
    db: &mut PgConnection,
    link: &str,
    member: &str,
) -> Result<bool, Error> {
    let file: String = sqlx::query_scalar("SELECT file_id FROM drive_links WHERE id=$1")
        .bind(link)
        .fetch_one(&mut *db)
        .await?;
    Ok(host.reads(db, &file, member).await?)
}

/// Whoever connected this Drive account.
pub(crate) async fn member_of(
    db: &mut PgConnection,
    account: &str,
) -> Result<Option<String>, Error> {
    Ok(
        sqlx::query_scalar("SELECT member FROM drive_accounts WHERE account=$1")
            .bind(account)
            .fetch_optional(db)
            .await?,
    )
}

/// Who saved what a push carried.
pub(crate) async fn editor_of(
    db: &mut PgConnection,
    operation: &str,
) -> Result<Option<String>, Error> {
    Ok(sqlx::query_scalar(
        "SELECT v.author FROM drive_pushes p JOIN file_revisions v ON v.id=p.queued_revision
         WHERE p.operation=$1",
    )
    .bind(operation)
    .fetch_optional(db)
    .await?)
}

/// The last two to be told what nobody else can be: the holder, then the owner.
pub(crate) async fn fallbacks(
    db: &mut PgConnection,
    link: &str,
) -> Result<[(&'static str, String); 2], Error> {
    let (holder, owner): (String, String) = sqlx::query_as(
        "SELECT g.member, l.owner FROM drive_links l JOIN drive_grants g ON g.id=l.grant_id
         WHERE l.id=$1",
    )
    .bind(link)
    .fetch_one(db)
    .await?;
    Ok([("holder", holder), ("owner", owner)])
}

/// One entry in a member's inbox for each notice.
pub(crate) async fn address(db: &mut PgConnection, notice: i64, member: &str) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO drive_notice_entries(notice_id,member) VALUES ($1,$2)
         ON CONFLICT DO NOTHING",
    )
    .bind(notice)
    .bind(member)
    .execute(db)
    .await?;
    Ok(())
}

/// One line of the audit: whom a notice was meant for, and what came of it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Audit<'a> {
    pub notice: i64,
    pub role: &'a str,
    pub intended: &'a str,
    pub actual: Option<&'a str>,
    pub reason: Option<&'a str>,
    pub outcome: &'a str,
}

pub(crate) async fn audit(db: &mut PgConnection, line: Audit<'_>, at: i64) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO drive_notice_audit(notice_id,role,intended,actual,reason,outcome,at)
         VALUES ($1,$2,$3,$4,$5,$6,$7) ON CONFLICT DO NOTHING",
    )
    .bind(line.notice)
    .bind(line.role)
    .bind(line.intended)
    .bind(line.actual)
    .bind(line.reason)
    .bind(line.outcome)
    .bind(at)
    .execute(db)
    .await?;
    Ok(())
}

/// An inbox entry that has not arrived as it is now.
#[derive(Clone, Debug)]
pub(crate) struct Undelivered {
    pub notice: i64,
    pub member: String,
    pub kind: String,
    pub file: String,
    pub lines: Vec<String>,
    pub version: i32,
    pub tries: i32,
}

pub(crate) async fn undelivered(
    db: &mut PgConnection,
    link: &str,
    now: i64,
) -> Result<Vec<Undelivered>, Error> {
    let rows = sqlx::query_as::<_, (i64, String, String, String, String, i32, i32)>(
        "SELECT n.id, e.member, n.kind, l.file_id, n.lines, n.version, e.tries
         FROM drive_notice_entries e JOIN drive_notices n ON n.id=e.notice_id
           JOIN drive_links l ON l.id=n.link_id
         WHERE n.link_id=$1 AND e.delivered<n.version AND e.failed_at IS NULL AND e.look_at<=$2
         ORDER BY n.id, e.member",
    )
    .bind(link)
    .bind(now)
    .fetch_all(db)
    .await?;
    let entry =
        |(notice, member, kind, file, lines, version, tries): (_, _, _, _, String, _, _)| {
            Undelivered {
                notice,
                member,
                kind,
                file,
                lines: serde_json::from_str(&lines).unwrap_or_default(),
                version,
                tries,
            }
        };
    Ok(rows.into_iter().map(entry).collect())
}

/// The links with inbox entries to deliver and no job for it, and when.
pub(crate) async fn to_notify(db: &mut PgConnection) -> Result<Vec<(String, i64)>, Error> {
    Ok(sqlx::query_as(
        "SELECT n.link_id, min(e.look_at) FROM drive_notice_entries e
           JOIN drive_notices n ON n.id=e.notice_id
         WHERE e.delivered<n.version AND e.failed_at IS NULL
         AND NOT EXISTS (SELECT FROM drive_jobs j WHERE j.link_id=n.link_id
           AND j.kind='notify' AND j.state='queued') GROUP BY 1 ORDER BY 1",
    )
    .fetch_all(db)
    .await?)
}

pub(crate) async fn mark_delivered(
    db: &mut PgConnection,
    entry: &Undelivered,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_notice_entries SET delivered=greatest(delivered,$3), tries=0
         WHERE notice_id=$1 AND member=$2",
    )
    .bind(entry.notice)
    .bind(&entry.member)
    .bind(entry.version)
    .execute(db)
    .await?;
    Ok(())
}

/// Try again at `next`, or give this member up.
pub(crate) async fn mark_failed(
    db: &mut PgConnection,
    entry: &Undelivered,
    next: Option<i64>,
    at: i64,
) -> Result<(), Error> {
    sqlx::query(
        "UPDATE drive_notice_entries SET tries=tries+1, look_at=coalesce($3,look_at),
           failed_at=CASE WHEN $3::bigint IS NULL THEN $4 END WHERE notice_id=$1 AND member=$2",
    )
    .bind(entry.notice)
    .bind(&entry.member)
    .bind(next)
    .bind(at)
    .execute(db)
    .await?;
    Ok(())
}

/// Whether a member has been given up for this notice.
pub(crate) async fn has_failed(
    db: &mut PgConnection,
    notice: i64,
    member: &str,
) -> Result<bool, Error> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM drive_notice_entries
         WHERE notice_id=$1 AND member=$2 AND failed_at IS NOT NULL)",
    )
    .bind(notice)
    .bind(member)
    .fetch_one(db)
    .await?)
}

/// Who saved the file's head.
pub(crate) async fn head_author(db: &mut PgConnection, file: &str) -> Result<String, Error> {
    Ok(sqlx::query_scalar(
        "SELECT v.author FROM file_heads h JOIN file_revisions v ON v.id=h.revision_id
         WHERE h.file_id=$1",
    )
    .bind(file)
    .fetch_one(db)
    .await?)
}

/// Who Drive said last changed a revision, if it ever did.
pub(crate) async fn last_user(
    db: &mut PgConnection,
    link: &str,
    revision: &str,
) -> Result<Option<String>, Error> {
    Ok(sqlx::query_scalar(
        "SELECT last_user FROM drive_observations WHERE link_id=$1 AND revision_id=$2
         AND last_user IS NOT NULL ORDER BY seq LIMIT 1",
    )
    .bind(link)
    .bind(revision)
    .fetch_optional(db)
    .await?)
}

/// The roles for which a member was to get a notice.
pub(crate) async fn roles(
    db: &mut PgConnection,
    notice: i64,
    member: &str,
) -> Result<Vec<(String, String)>, Error> {
    Ok(sqlx::query_as(
        "SELECT DISTINCT role, intended FROM drive_notice_audit
         WHERE notice_id=$1 AND actual=$2 AND outcome IN ('queued','rerouted') ORDER BY 1,2",
    )
    .bind(notice)
    .bind(member)
    .fetch_all(db)
    .await?)
}

/// Notices of a link that reached nobody.
pub(crate) async fn unreachable(db: &mut PgConnection, link: &str) -> Result<i64, Error> {
    Ok(sqlx::query_scalar(
        "SELECT count(DISTINCT n.id) FROM drive_notices n JOIN drive_notice_audit a
           ON a.notice_id=n.id WHERE n.link_id=$1 AND a.outcome='unreachable'",
    )
    .bind(link)
    .fetch_one(db)
    .await?)
}

/// Unresolved conflicts to be brought up, and when next.
pub(crate) async fn to_remind(db: &mut PgConnection) -> Result<Vec<(i64, String, i64)>, Error> {
    Ok(sqlx::query_as(
        "SELECT d.id, d.link_id, d.remind_at FROM drive_divergences d
           JOIN file_conflicts c ON c.id=d.conflict_id JOIN drive_links l ON l.id=d.link_id
         WHERE d.closed_at IS NULL AND c.resolved_by IS NULL AND l.ended_at IS NULL
         ORDER BY d.id",
    )
    .fetch_all(db)
    .await?)
}

/// Count a reminder, unless another worker has just made it.
pub(crate) async fn reminded(
    db: &mut PgConnection,
    id: i64,
    due: i64,
    next: i64,
) -> Result<Option<i32>, Error> {
    Ok(sqlx::query_scalar(
        "UPDATE drive_divergences SET reminded=reminded+1, remind_at=$3
         WHERE id=$1 AND remind_at=$2 AND closed_at IS NULL RETURNING reminded",
    )
    .bind(id)
    .bind(due)
    .bind(next)
    .fetch_optional(db)
    .await?)
}
