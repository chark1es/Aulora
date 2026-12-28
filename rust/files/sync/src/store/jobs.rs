use crate::{
    Error,
    rules::{WAITED_MS, budget::Phase},
};
use sqlx::{AssertSqlSafe, PgConnection, Row};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobKind {
    Push,
    Pull,
    Drain,
    FullBytes,
    Retire,
    /// Step 4: list, place and pin what a push displaced.
    Inspect,
    /// Fetch one pinned revision into the log.
    Capture,
    /// Make the conflicted copy of a link whose sides differ.
    Copy,
    /// Give and take access to a conflicted copy, as the original has it.
    Share,
    /// Take an explicit resolution to Drive.
    Deliver,
    /// Put notices into inboxes.
    Notify,
}

impl JobKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Push => "push",
            Self::Pull => "pull",
            Self::Drain => "drain",
            Self::FullBytes => "full_bytes",
            Self::Retire => "retire",
            Self::Inspect => "inspect",
            Self::Capture => "capture",
            Self::Copy => "copy",
            Self::Share => "share",
            Self::Deliver => "deliver",
            Self::Notify => "notify",
        }
    }

    fn parse(text: &str) -> Self {
        match text {
            "push" => Self::Push,
            "pull" => Self::Pull,
            "drain" => Self::Drain,
            "full_bytes" => Self::FullBytes,
            "inspect" => Self::Inspect,
            "capture" => Self::Capture,
            "copy" => Self::Copy,
            "share" => Self::Share,
            "deliver" => Self::Deliver,
            "notify" => Self::Notify,
            _ => Self::Retire,
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Job {
    pub id: i64,
    pub link: Option<String>,
    pub grant: Option<String>,
    pub log: Option<String>,
    pub session: Option<String>,
    pub kind: JobKind,
    pub not_before: i64,
    pub deadline: i64,
    pub operation: Option<String>,
    pub asked: i32,
    /// For a capture.
    pub revision: Option<String>,
}

pub(crate) struct NewJob<'a> {
    pub kind: JobKind,
    pub link: &'a str,
    pub session: Option<&'a str>,
    pub not_before: i64,
    pub deadline: i64,
    pub queued: Option<i64>,
}

/// Queue a job unless the same one is queued already.
pub(crate) async fn enqueue(db: &mut PgConnection, job: NewJob<'_>) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO drive_jobs(kind,link_id,session_id,not_before,deadline,queued)
         VALUES ($1,$2,$3,$4,$5,$6)
         ON CONFLICT (link_id, kind, (coalesce(session_id,'')), (coalesce(revision_id,'')))
         WHERE state = 'queued'
         DO UPDATE SET asked=drive_jobs.asked+1",
    )
    .bind(job.kind.as_str())
    .bind(job.link)
    .bind(job.session)
    .bind(job.not_before)
    .bind(job.deadline)
    .bind(job.queued)
    .execute(db)
    .await?;
    Ok(())
}

/// Queue the capture of one pinned revision, unless it is queued already.
pub(crate) async fn enqueue_capture(
    db: &mut PgConnection,
    link: &str,
    revision: &str,
    now: i64,
    deadline: i64,
) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO drive_jobs(kind,link_id,revision_id,not_before,deadline)
         VALUES ('capture',$1,$2,$3,$4) ON CONFLICT DO NOTHING",
    )
    .bind(link)
    .bind(revision)
    .bind(now)
    .bind(deadline)
    .execute(db)
    .await?;
    Ok(())
}

/// A worker takes the job now. The time in which it was due and nobody had it is given back: the
/// server was off, or others were before it. `free` is when the last worker lost it. What waits for
/// a full upload keeps its own deadline (K14).
pub(crate) async fn give_back_wait(
    db: &mut PgConnection,
    job: &mut Job,
    free: i64,
    now: i64,
) -> Result<(), Error> {
    let waited = now - job.not_before.max(free);
    if waited < WAITED_MS || job.kind == JobKind::FullBytes {
        return Ok(());
    }
    sqlx::query("UPDATE drive_jobs SET deadline=deadline+$2, not_before=$3 WHERE id=$1")
        .bind(job.id)
        .bind(waited)
        .bind(now)
        .execute(db)
        .await?;
    (job.deadline, job.not_before) = (job.deadline + waited, now);
    Ok(())
}

/// Since when the oldest job that moves a version is due and in nobody's hands, if that is since
/// `before` or longer: of one link, or of all.
pub async fn waiting_since(
    db: &mut PgConnection,
    link: Option<&str>,
    before: i64,
    now: i64,
) -> Result<Option<i64>, Error> {
    Ok(sqlx::query_scalar(
        "SELECT min(j.not_before) FROM drive_jobs j LEFT JOIN drive_links l ON l.id=j.link_id
         WHERE j.state='queued' AND j.kind IN ('push','pull','deliver','drain')
         AND ($1::text IS NULL OR j.link_id=$1) AND j.not_before<=$2
         AND j.lease_until<=$3 AND coalesce(l.lease_until,0)<=$3",
    )
    .bind(link)
    .bind(before)
    .bind(now)
    .fetch_one(db)
    .await?)
}

/// Claim a capture, or its next `lease` if it is this worker's already. The
/// generation it runs under, or nothing if another worker has it.
pub(crate) async fn claim_job(
    db: &mut PgConnection,
    job: i64,
    now: i64,
    lease_until: i64,
) -> Result<Option<i64>, Error> {
    Ok(sqlx::query_scalar(
        "UPDATE drive_jobs SET generation=generation+1, lease_until=$3
         WHERE id=$1 AND state='queued' AND not_before<=$2 AND lease_until<=$2
         RETURNING generation",
    )
    .bind(job)
    .bind(now)
    .bind(lease_until)
    .fetch_optional(db)
    .await?)
}

/// Whether a capture is still this worker's. Changes the row, so that a commit of
/// the log whose snapshot is older than a takeover starts again. The caller holds
/// the link's lock.
pub(crate) async fn hold_job(
    db: &mut PgConnection,
    job: i64,
    generation: i64,
    lease_until: i64,
) -> Result<(), Error> {
    let held = sqlx::query(
        "UPDATE drive_jobs SET lease_until=greatest(lease_until,$3)
         WHERE id=$1 AND generation=$2 AND state='queued'",
    )
    .bind(job)
    .bind(generation)
    .bind(lease_until)
    .execute(db)
    .await?;
    if held.rows_affected() == 1 {
        Ok(())
    } else {
        Err(Error::Stale)
    }
}

pub(crate) async fn enqueue_drain(
    db: &mut PgConnection,
    grant: &str,
    log: &str,
    now: i64,
    deadline: i64,
) -> Result<(), Error> {
    sqlx::query(
        "INSERT INTO drive_jobs(kind,grant_id,log,not_before,deadline)
         VALUES ('drain',$1,$2,$3,$4)
         ON CONFLICT (grant_id, log) WHERE state = 'queued' AND kind = 'drain'
         DO UPDATE SET asked=drive_jobs.asked+1",
    )
    .bind(grant)
    .bind(log)
    .bind(now)
    .bind(deadline)
    .execute(db)
    .await?;
    Ok(())
}

/// Queue a pull or drain like the one just closed, for a request that came
/// while it ran.
pub(crate) async fn ask_again(
    db: &mut PgConnection,
    job: &Job,
    now: i64,
    deadline: i64,
) -> Result<(), Error> {
    if !matches!(job.kind, JobKind::Pull | JobKind::Drain) {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO drive_jobs(kind,link_id,grant_id,log,not_before,deadline)
         VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(job.kind.as_str())
    .bind(&job.link)
    .bind(&job.grant)
    .bind(&job.log)
    .bind(now)
    .bind(deadline)
    .execute(db)
    .await?;
    Ok(())
}

pub(crate) async fn load_job(db: &mut PgConnection, id: i64) -> Result<Option<Job>, Error> {
    let row = sqlx::query("SELECT * FROM drive_jobs WHERE id=$1 AND state='queued'")
        .bind(id)
        .fetch_optional(db)
        .await?;
    let Some(row) = row else { return Ok(None) };
    Ok(Some(Job {
        id: row.try_get("id")?,
        link: row.try_get("link_id")?,
        grant: row.try_get("grant_id")?,
        log: row.try_get("log")?,
        session: row.try_get("session_id")?,
        kind: JobKind::parse(row.try_get("kind")?),
        not_before: row.try_get("not_before")?,
        deadline: row.try_get("deadline")?,
        operation: row.try_get("operation")?,
        asked: row.try_get("asked")?,
        revision: row.try_get("revision_id")?,
    }))
}

/// The first job of one person that is due.
#[derive(Debug)]
pub(crate) struct Due {
    pub id: i64,
    /// Whose Google account it uses.
    pub holder: String,
    /// Who may see a copy comes before all else.
    pub later: bool,
    pub not_before: i64,
}

/// For each person the next due job whose link nobody holds. A capture has a claim of its own.
pub(crate) async fn due(db: &mut PgConnection, now: i64) -> Result<Vec<Due>, Error> {
    let rows: Vec<(i64, String, bool, i64)> = sqlx::query_as(
        "SELECT DISTINCT ON (holder) j.id, coalesce(g.member,'') AS holder,
           j.kind<>'share' AS later, j.not_before
         FROM drive_jobs j LEFT JOIN drive_links l ON l.id=j.link_id
         LEFT JOIN drive_grants g ON g.id=coalesce(l.grant_id,j.grant_id)
         WHERE j.state='queued' AND j.not_before<=$1 AND j.lease_until<=$1
         AND (l.id IS NULL OR j.kind='capture' OR l.lease_until<=$1)
         ORDER BY holder, later, j.not_before, j.id",
    )
    .bind(now)
    .fetch_all(db)
    .await?;
    let due = |(id, holder, later, not_before)| Due {
        id,
        holder,
        later,
        not_before,
    };
    Ok(rows.into_iter().map(due).collect())
}

/// Which counter a retry comes out of.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Counter {
    Provider(Phase),
    /// The R7 status queries before a push.
    Probe,
}

/// Take one retry, if the budget still has one.
pub(crate) async fn draw(
    db: &mut PgConnection,
    job: i64,
    counter: Counter,
) -> Result<Option<i32>, Error> {
    let (column, limit) = match counter {
        Counter::Provider(Phase::After) => ("post_retries", Phase::After.limit()),
        Counter::Provider(phase) => ("retries", phase.limit()),
        Counter::Probe => ("probe_retries", Phase::Job.limit()),
    };
    // The column is one of three literals above.
    Ok(sqlx::query_scalar(AssertSqlSafe(format!(
        "UPDATE drive_jobs SET {column}={column}+1 WHERE id=$1 AND {column}<$2 RETURNING {column}"
    )))
    .bind(job)
    .bind(limit)
    .fetch_optional(db)
    .await?)
}

pub(crate) async fn set_operation(
    db: &mut PgConnection,
    job: i64,
    operation: &str,
) -> Result<(), Error> {
    sqlx::query("UPDATE drive_jobs SET operation=$2 WHERE id=$1")
        .bind(job)
        .bind(operation)
        .execute(db)
        .await?;
    Ok(())
}

pub(crate) async fn set_deadline(
    db: &mut PgConnection,
    job: i64,
    deadline: i64,
) -> Result<(), Error> {
    sqlx::query("UPDATE drive_jobs SET deadline=$2 WHERE id=$1")
        .bind(job)
        .bind(deadline)
        .execute(db)
        .await?;
    Ok(())
}
