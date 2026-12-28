//! What a person may see and do about a link.

use super::{Engine, access::AUDIENCE};
use crate::{
    Drive, Error,
    rules::{EARLY_PURGE, PIN_HEADROOM, PUSH_DEADLINE_MS, capture::RESERVE},
    store::{self, COPY_DONE, Ending, Link, LinkState},
};
use aulora_files::{Actor, Host, ObjectStore};
use sqlx::PgConnection;

/// What an editor sees about a link.
#[derive(Clone, Debug)]
pub struct LinkStatus {
    pub state: LinkState,
    /// Every open reason why the link does not go on, oldest first. Each closes
    /// by itself.
    pub reasons: Vec<String>,
    /// Why jobs paused, and what a push still waits for. A save that will not
    /// reach Drive by itself is always here or in `reasons`.
    pub notices: Vec<String>,
    /// Since when a version waits for a worker, once that has taken ten minutes. It goes on by
    /// itself.
    pub waiting_since: Option<i64>,
    /// Who reads and edits the file now, to be handed to `approve_audience`.
    /// Only for those who may approve it: the file's editors.
    pub audience: Option<String>,
    pub revision: i64,
    pub drive_revision: String,
    /// What could not be proven or recovered, for good, oldest first.
    pub gaps: Vec<GapNote>,
    /// `(kind, subject, detail)` for what is still to be looked at or delivered.
    pub owed: Vec<(String, String, String)>,
    /// The versions recovered from Drive's history, oldest first.
    pub captures: Vec<Capture>,
    pub pins: Pins,
    /// The conflicted copy, once there is one.
    pub copy: Option<CopyStatus>,
    /// What is still open if the link ends now, to be handed to `end_link`. Only for
    /// those who may end it.
    pub ending: Option<Ending>,
    /// It is the link of a conflicted copy, which only sends.
    pub is_copy: bool,
}

/// The one conflicted copy of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyStatus {
    pub drive_file: String,
    pub name: String,
    /// Its own link, which `status` and `retry` take too.
    pub link: Option<String>,
    /// Everybody who may see the original sees it, and nobody else.
    pub delivered: bool,
    /// Why it is not delivered, if that is known.
    pub withheld: Option<String>,
    /// The conflict that it was made for is decided. Nothing goes to it until the next one.
    pub over: bool,
}

/// One durable gap.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GapNote {
    pub id: i64,
    /// Whether a person has reviewed, supplied or acknowledged it.
    pub reviewed: bool,
    /// `G1` to `G8`.
    pub reason: String,
    pub detail: String,
    /// The Drive revision it is about, if it is about one.
    pub revision: Option<String>,
}

/// A Drive version that Aulora holds beside the file's head.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Capture {
    pub drive_revision: String,
    /// Its revision in Aulora's log.
    pub revision: i64,
    /// The revision its branch forks from.
    pub base: i64,
    /// Whether a person has resolved that branch.
    pub resolved: bool,
    /// Who Drive says last changed it, if anyone.
    pub author: Option<String>,
}

/// What Drive's history of the file holds, as far as it is known. A listing may
/// leave revisions out, so nothing here says how many there are.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pins {
    /// Revisions in the last complete listing: at least this many exist.
    pub listed: usize,
    /// At least this many are pinned.
    pub pinned: usize,
    /// At most this many more pins will be asked for: 180 less `pinned`.
    pub headroom: usize,
    /// At least this many are not pinned.
    pub unpinned: usize,
    /// With 100 unpinned revisions, the next upload can make Drive purge older
    /// ones before their 30 days are over.
    pub early_purge: bool,
    /// Pins that stay because of Aulora: `(Drive revision, why nobody can say that
    /// they are Aulora's)`. None is ever taken back.
    pub kept: Vec<(String, String)>,
}

/// A paused job speaks until a later one of its kind has ended, so that a pull
/// never silences a push. A paused push whose save the pair has since reached
/// another way has nothing left to say.
const NOTICES: &str = "SELECT j.why FROM drive_jobs j JOIN drive_links l ON l.id=j.link_id
    JOIN file_heads h ON h.file_id=l.file_id
    WHERE l.id=$1 AND j.state='paused' AND NOT EXISTS (SELECT FROM drive_jobs k
      WHERE k.link_id=j.link_id AND k.kind=j.kind AND k.id>j.id AND k.state<>'queued'
      AND k.session_id IS NOT DISTINCT FROM j.session_id)
    AND (j.kind<>'push' OR h.revision_id<>l.pair_revision)
    UNION ALL SELECT 'Drive holds every byte but has not committed them' FROM drive_jobs
    WHERE link_id=$1 AND kind='full_bytes' AND state='queued'";

async fn gaps(db: &mut PgConnection, link: &str) -> Result<Vec<GapNote>, Error> {
    let rows = sqlx::query_as::<_, (i64, bool, String, String, Option<String>)>(
        "SELECT id, detail=$2 OR EXISTS (SELECT FROM drive_reviews r WHERE r.gap_id=g.id), reason,
           detail, revision_id FROM drive_gaps g WHERE link_id=$1 ORDER BY id",
    )
    .bind(link)
    // Nobody has to do anything about it: Drive has the version, as without Aulora.
    .bind(RESERVE)
    .fetch_all(db)
    .await?;
    let gap = |(id, reviewed, reason, detail, revision)| GapNote {
        id,
        reviewed,
        reason,
        detail,
        revision,
    };
    Ok(rows.into_iter().map(gap).collect())
}

async fn captures(db: &mut PgConnection, link: &str) -> Result<Vec<Capture>, Error> {
    let rows = sqlx::query_as::<_, (String, i64, i64, bool, Option<String>)>(
        "SELECT c.revision_id, c.captured, c.base_revision, NOT EXISTS (SELECT FROM file_events e
           JOIN file_conflicts b ON b.id=e.conflict_id WHERE e.revision_id=c.captured
           AND b.branch=c.branch AND b.resolved_by IS NULL), c.last_user
         FROM drive_captures c WHERE c.link_id=$1 ORDER BY c.captured",
    )
    .bind(link)
    .fetch_all(db)
    .await?;
    let capture = |(drive_revision, revision, base, resolved, author)| Capture {
        drive_revision,
        revision,
        base,
        resolved,
        author,
    };
    Ok(rows.into_iter().map(capture).collect())
}

/// The last complete listing, and the pins the journal knows of that it does not
/// show.
async fn pins(db: &mut PgConnection, link: &Link) -> Result<Pins, Error> {
    let listed: i32 = sqlx::query_scalar("SELECT listed FROM drive_links WHERE id=$1")
        .bind(&link.id)
        .fetch_one(&mut *db)
        .await?;
    let listed = listed.max(0) as usize;
    // A pin made since then is in the journal, and one deleted since is not
    // counted any more.
    let pinned: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM (SELECT json_array_elements_text(listed_pinned::json) AS id
             FROM drive_links WHERE id=$1
           UNION SELECT revision_id FROM drive_pins WHERE drive_file_id=$2 AND state<>'intended')
           AS p WHERE NOT EXISTS (SELECT FROM drive_pins g WHERE g.drive_file_id=$2
             AND g.revision_id=p.id AND g.gone_at IS NOT NULL)",
    )
    .bind(&link.id)
    .bind(&link.drive_file)
    .fetch_one(&mut *db)
    .await?;
    let pinned = usize::try_from(pinned).unwrap_or(0);
    let kept = sqlx::query_as(
        "SELECT revision_id, coalesce(reason,state) FROM drive_pins WHERE drive_file_id=$1
         AND state NOT IN ('external','intended') AND gone_at IS NULL ORDER BY at,revision_id",
    );
    let unpinned = listed.saturating_sub(pinned);
    Ok(Pins {
        listed,
        pinned,
        headroom: PIN_HEADROOM.saturating_sub(pinned),
        unpinned,
        early_purge: unpinned >= EARLY_PURGE,
        kept: kept.bind(&link.drive_file).fetch_all(db).await?,
    })
}

async fn copy(
    host: &dyn Host,
    db: &mut PgConnection,
    link: &str,
) -> Result<Option<CopyStatus>, Error> {
    let row = sqlx::query_as::<_, (String, String, Option<String>, bool, Option<String>, bool)>(
        "SELECT c.drive_file, c.name, c.copy_link, c.copy_link IS NOT NULL AND NOT EXISTS
           (SELECT FROM drive_halts h WHERE h.link_id=c.copy_link AND h.closed_at IS NULL
            AND h.reason=$2), c.withheld, EXISTS (SELECT FROM drive_halts h
            WHERE h.link_id=c.copy_link AND h.closed_at IS NULL AND h.reason=$3)
         FROM drive_copies c WHERE c.link_id=$1",
    )
    .bind(link)
    .bind(store::COPY_ACCESS)
    .bind(COPY_DONE)
    .fetch_optional(db)
    .await?;
    let Some((drive_file, name, link, delivered, withheld, over)) = row else {
        return Ok(None);
    };
    Ok(Some(CopyStatus {
        drive_file,
        name: host.open(&name)?,
        link,
        delivered,
        withheld,
        over,
    }))
}

/// The links of a file that people have to know of: the original's first, and that of a
/// conflicted copy as long as its conflict is open. The caller has checked who asks.
pub async fn links_of(db: &mut PgConnection, file: &str) -> Result<Vec<String>, Error> {
    Ok(sqlx::query_scalar(
        "SELECT l.id FROM drive_links l WHERE l.file_id=$1 AND l.ended_at IS NULL
         AND NOT EXISTS (SELECT FROM drive_halts h WHERE h.link_id=l.id
           AND h.closed_at IS NULL AND h.reason=$2) ORDER BY l.copy_of IS NOT NULL, l.id",
    )
    .bind(file)
    .bind(COPY_DONE)
    .fetch_all(db)
    .await?)
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    pub async fn status(&self, actor: &Actor, link: &str) -> Result<LinkStatus, Error> {
        let mut db = self.pool.acquire().await?;
        let found = self.readable(&mut db, actor, link).await?;
        let editor = self
            .files
            .host()
            .edits(&mut db, &found.file, &actor.member)
            .await?;
        let audience = match editor {
            true => Some(self.files.host().audience(&mut db, &found.file).await?),
            false => None,
        };
        let reasons = sqlx::query_scalar(
            "SELECT reason FROM drive_halts WHERE link_id=$1 AND closed_at IS NULL ORDER BY id",
        );
        let pins = pins(&mut db, &found).await?;
        let owed = sqlx::query_as(
            "SELECT kind,subject,detail FROM drive_owed
             WHERE link_id=$1 AND closed_at IS NULL ORDER BY id",
        );
        let mut notices: Vec<String> = sqlx::query_scalar(NOTICES)
            .bind(link)
            .fetch_all(&mut *db)
            .await?;
        if store::unreachable(&mut db, link).await? > 0 {
            notices.push("a notice about this file could not reach anybody".into());
        }
        let ends = !found.ended
            && found.copy_of.is_none()
            && self.may_end(&mut db, &found, &actor.member).await?;
        let ending = match ends {
            true => Some(store::ending(&mut db, link).await?),
            false => None,
        };
        let now = self.now();
        let waiting_since = match found.state {
            LinkState::Stopped => None,
            _ => store::waiting_since(&mut db, Some(link), now - PUSH_DEADLINE_MS, now).await?,
        };
        Ok(LinkStatus {
            waiting_since,
            ending,
            is_copy: found.copy_of.is_some(),
            audience,
            state: found.state,
            reasons: reasons.bind(link).fetch_all(&mut *db).await?,
            notices,
            copy: copy(self.files.host(), &mut db, link).await?,
            revision: found.pair.revision,
            drive_revision: found.pair.drive_revision,
            gaps: gaps(&mut db, link).await?,
            captures: captures(&mut db, link).await?,
            pins,
            owed: owed.bind(link).fetch_all(&mut *db).await?,
        })
    }

    /// An editor asks for a paused job to be tried again, and for the versions
    /// that could not be fetched. Their gaps stay on record.
    pub async fn retry(&self, actor: &Actor, link: &str) -> Result<(), Error> {
        let mut db = self.pool.acquire().await?;
        let found = self.editable(&mut db, actor, link).await?;
        drop(db);
        let mut db = self.begin().await?;
        store::lock_ledger(&mut db, &found.id).await?;
        let now = self.now();
        if store::reopen_lost(&mut db, &found.id, now).await? > 0 {
            self.account_in(&mut db, &found.id).await?;
            if store::load_link(&mut db, &found.id).await?.state != LinkState::Stopped {
                self.queue_pull(&mut db, &found.id).await?;
            }
        }
        store::look_now(&mut db, &found.id, now).await?;
        sqlx::query("UPDATE drive_jobs SET state='done' WHERE link_id=$1 AND state='paused'")
            .bind(&found.id)
            .execute(&mut *db)
            .await?;
        self.commit(db, "retry").await
    }

    /// An editor lets sync go on with the audience they reviewed, as `status`
    /// gave it. Refused if it has changed since. Every other reason stays.
    pub async fn approve_audience(
        &self,
        actor: &Actor,
        link: &str,
        reviewed: &str,
    ) -> Result<(), Error> {
        let mut db = self.pool.acquire().await?;
        let found = self.editable(&mut db, actor, link).await?;
        // A conflicted copy is read by whoever reads the file, so one yes is for both links.
        let own = found.copy_of.clone().unwrap_or_else(|| found.id.clone());
        let copy = store::find_copy(self.files.host(), &mut db, &own).await?;
        let copy = copy.and_then(|copy| copy.link);
        drop(db);
        let mut db = self.begin().await?;
        // Here and not before: somebody can move the file at the same moment. It stays
        // where it is until this is over.
        let host = self.files.host();
        let agrees = host.agrees(&mut db, &found.file, &actor.member).await?;
        store::lock_links(&mut db, &own, copy.as_deref()).await?;
        let links: Vec<String> = [Some(own), copy].into_iter().flatten().collect();
        let mut waited = false;
        for link in &links {
            waited |= store::lift(&mut db, link, AUDIENCE, self.now()).await?;
        }
        // A grant that changes from here on differs from what is stored, and
        // stops the link again.
        let refused = if !agrees {
            Some("only somebody who manages the workspace can agree to this")
        } else if host.audience(&mut db, &found.file).await? != reviewed {
            Some("the audience changed: review it again")
        } else if !waited {
            Some("no audience is waiting for review")
        } else {
            None
        };
        if let Some(why) = refused {
            db.rollback().await?;
            return Err(Error::Invalid(why));
        }
        sqlx::query("UPDATE drive_links SET audience=$2 WHERE id=ANY($1)")
            .bind(&links)
            .bind(reviewed)
            .execute(&mut *db)
            .await?;
        // What came meanwhile was found and not fetched.
        for link in &links {
            self.queue_pull(&mut db, link).await?;
            store::look_now(&mut db, link, self.now()).await?;
        }
        self.commit(db, "approve the audience").await
    }

    /// The link, if the actor may read its file. A link that does not exist and
    /// one they may not see answer alike.
    pub(super) async fn readable(
        &self,
        db: &mut PgConnection,
        actor: &Actor,
        link: &str,
    ) -> Result<Link, Error> {
        self.files.verify(actor).await?;
        let found = store::find_link(db, link).await?;
        let found = found.ok_or(aulora_files::Error::Denied)?;
        self.files.head(actor, &found.file).await?;
        Ok(found)
    }

    pub(super) async fn editable(
        &self,
        db: &mut PgConnection,
        actor: &Actor,
        link: &str,
    ) -> Result<Link, Error> {
        let found = self.readable(db, actor, link).await?;
        if found.ended {
            return Err(Error::Invalid(super::access::ENDED));
        }
        if self
            .files
            .host()
            .edits(db, &found.file, &actor.member)
            .await?
        {
            Ok(found)
        } else {
            Err(aulora_files::Error::Denied.into())
        }
    }
}
