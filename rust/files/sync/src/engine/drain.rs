//! Discovery: one Changes log at a time, each page's observations, jobs and
//! cursor committing together.

use super::{
    Engine, Planted,
    call::{Budget, context, point},
    observe::take,
};
use crate::{
    Call, Change, ChangesQuery, Drive, DriveError, Error,
    rules::{PUSH_DEADLINE_MS, REQUEST_MS, pull},
    store::{self, Gap, Link, NewJob, Obs, Source},
};
use aulora_files::ObjectStore;
use sqlx::PgConnection;

/// A user's log, or a shared drive's, as one grant reads it.
pub(crate) struct Log {
    pub grant: String,
    pub reference: String,
    /// `user`, or the shared drive's ID.
    pub name: String,
}

impl Log {
    pub fn of(link: &Link) -> Self {
        Self {
            grant: link.grant.clone(),
            reference: link.reference.clone(),
            name: link.log().to_owned(),
        }
    }

    fn drive(&self) -> Option<&str> {
        (self.name != "user").then_some(self.name.as_str())
    }

    fn call(&self) -> Call {
        Call {
            grant: self.reference.clone(),
            timeout_ms: REQUEST_MS,
            shared_drive: self.drive().map(str::to_owned),
        }
    }
}

const WATCHING: &str = "SELECT id FROM drive_links WHERE grant_id=$1
    AND coalesce(drive_id,'user')=$2 AND ($3::text IS NULL OR drive_file_id=$3)
    AND ended_at IS NULL ORDER BY id";

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    async fn cursor(&self, log: &Log) -> Result<Option<String>, Error> {
        Ok(
            sqlx::query_scalar("SELECT token FROM drive_cursors WHERE grant_id=$1 AND log=$2")
                .bind(&log.grant)
                .bind(&log.name)
                .fetch_optional(&self.pool)
                .await?,
        )
    }

    pub(crate) async fn start_token(&self, log: &Log, budget: Budget<'_>) -> Result<String, Error> {
        let call = log.call();
        self.call(budget, point!("start page token"), || {
            self.drive
                .start_page_token(&call, log.drive(), log.drive().is_some())
        })
        .await
    }

    /// Take a new token, then reconcile every linked ID: what happened before
    /// the token is not in the log.
    async fn restart_log(&self, log: &Log, budget: Budget<'_>) -> Result<(), Error> {
        let token = self.start_token(log, budget).await?;
        let mut db = self.begin().await?;
        // Links, their jobs, then the cursor: the order of a page.
        let links = watching(&mut db, log, None).await?;
        for link in &links {
            store::lock_ledger(&mut db, link).await?;
        }
        for link in &links {
            self.queue_pull(&mut db, link).await?;
        }
        sqlx::query(
            "INSERT INTO drive_cursors VALUES ($1,$2,$3)
             ON CONFLICT (grant_id,log) DO UPDATE SET token=excluded.token",
        )
        .bind(&log.grant)
        .bind(&log.name)
        .bind(&token)
        .execute(&mut *db)
        .await?;
        self.commit(db, "restart the log").await
    }

    pub(crate) async fn queue_pull(&self, db: &mut PgConnection, link: &str) -> Result<(), Error> {
        let now = self.now();
        let job = NewJob {
            kind: store::JobKind::Pull,
            link,
            session: None,
            not_before: now,
            deadline: now + PUSH_DEADLINE_MS,
            queued: None,
        };
        store::enqueue(db, job).await
    }

    /// Drain a log to its end.
    pub(crate) async fn drain(&self, log: &Log, budget: Budget<'_>) -> Result<(), Error> {
        let Some(mut token) = self.cursor(log).await? else {
            return self.restart_log(log, budget).await;
        };
        loop {
            let call = log.call();
            let query = ChangesQuery {
                page_token: &token,
                drive_id: log.drive(),
                all_drives: log.drive().is_some(),
                include_items_from_all_drives: log.drive().is_some(),
            };
            let page = self
                .call(budget, point!("list changes"), || {
                    self.drive.list_changes(&call, &query)
                })
                .await;
            let page = match page {
                Err(Error::Drive(DriveError::PageExpired)) => {
                    return self.restart_log(log, budget).await;
                }
                page => page?,
            };
            let last = page.next.is_none();
            let next = page.next.or(page.new_start);
            let next = next.ok_or(Error::Drive(DriveError::Unreadable))?;
            self.apply_page(log, &page.changes, &token, &next).await?;
            if last {
                return Ok(());
            }
            if self.now() >= budget.deadline {
                return Err(DriveError::Timeout.into());
            }
            token = next;
        }
    }

    /// One page's observations, pull jobs and cursor, or none of them. Locks:
    /// links by ID, their copies, their jobs, then the cursor.
    async fn apply_page(
        &self,
        log: &Log,
        changes: &[Change],
        token: &str,
        next: &str,
    ) -> Result<(), Error> {
        if self.planted(Planted::CursorBeforeJobs) {
            let mut first = self.begin().await?;
            move_cursor(&mut first, log, token, next).await?;
            self.commit(first, "commit a cursor alone").await?;
        }
        let mut db = self.begin().await?;
        // Every ledger this page writes, locked by link ID before the first row.
        let mut touched = Vec::new();
        for change in changes {
            touched.extend(watching(&mut db, log, Some(&change.file_id)).await?);
        }
        touched.sort();
        touched.dedup();
        for link in touched.iter().filter(|_| self.ordered()) {
            store::lock_ledger(&mut db, link).await?;
        }
        // It may be who can see one of them that changed.
        store::look_at_copies(&mut db, &touched, self.now()).await?;
        for change in changes {
            for link in watching(&mut db, log, Some(&change.file_id)).await? {
                self.observe_change(&mut db, &link, change).await?;
                self.queue_pull(&mut db, &link).await?;
            }
        }
        // If another drain took this page the cursor stays where that one put
        // it. What Drive told this one may be newer, so it is kept all the same.
        move_cursor(&mut db, log, token, next).await?;
        self.commit(db, "commit a changes page").await
    }

    /// `Change.file` is a head observation ordered by `version`, never by time
    /// or page position (R21). One version with two heads inside an open push
    /// is G7 (C3).
    async fn observe_change(
        &self,
        db: &mut PgConnection,
        link: &str,
        change: &Change,
    ) -> Result<(), Error> {
        let Some(head) = change.head.as_ref().filter(|_| !change.removed) else {
            return Ok(());
        };
        let entry = self.entry(link, Source::Changes, None);
        let recorded = take(db, entry, &[Obs::head(head)]).await?;
        let newest = store::newest_head(db, link, recorded.seq).await?;
        let seen = pull::Seen {
            version: head.version,
            revision: head.revision.clone(),
            md5: head.md5.clone(),
        };
        if pull::order(newest.as_ref(), &seen) != pull::Order::Contradiction {
            return Ok(());
        }
        let open = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT FROM drive_pushes WHERE link_id=$1 AND phase<>'ended')",
        )
        .bind(link)
        .fetch_one(&mut *db)
        .await?;
        if open {
            let gap = Gap {
                revision: Some(&head.revision),
                ..Gap::of(link, None, "G7", "one version with two heads")
            };
            store::record_gap(db, gap, entry.at).await?;
        }
        Ok(())
    }
}

/// Move the cursor on, unless another drain already has.
async fn move_cursor(
    db: &mut PgConnection,
    log: &Log,
    token: &str,
    next: &str,
) -> Result<(), Error> {
    sqlx::query("UPDATE drive_cursors SET token=$4 WHERE grant_id=$1 AND log=$2 AND token=$3")
        .bind(&log.grant)
        .bind(&log.name)
        .bind(token)
        .bind(next)
        .execute(db)
        .await?;
    Ok(())
}

async fn watching(
    db: &mut PgConnection,
    log: &Log,
    drive_file: Option<&str>,
) -> Result<Vec<String>, Error> {
    Ok(sqlx::query_scalar(WATCHING)
        .bind(&log.grant)
        .bind(&log.name)
        .bind(drive_file)
        .fetch_all(db)
        .await?)
}

/// The context of a download, whose deadline grows with its size.
pub(crate) fn download_context(link: &Link, size: u64) -> Call {
    context(link, crate::rules::send_timeout(size))
}
