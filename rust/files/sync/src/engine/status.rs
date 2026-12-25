//! What a person may see and do about a link.

use super::{
    Engine,
    access::{AUDIENCE, audience, can_export},
};
use crate::{
    Drive, Error,
    store::{self, Link, LinkState},
};
use aulora_files::{Actor, ObjectStore};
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
    /// Who reads and edits the file now, to be handed to `approve_audience`.
    /// Only for those who may approve it: the file's editors.
    pub audience: Option<String>,
    pub revision: i64,
    pub drive_revision: String,
    /// `(G7 | G8, detail)`.
    pub gaps: Vec<(String, String)>,
    /// `(kind, subject, detail)` for what a later slice must do.
    pub owed: Vec<(String, String, String)>,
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

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    pub async fn status(&self, actor: &Actor, link: &str) -> Result<LinkStatus, Error> {
        let mut db = self.pool.acquire().await?;
        let found = self.readable(&mut db, actor, link).await?;
        let editor = can_export(&mut db, &found.file, &actor.member).await?;
        let audience = match editor {
            true => Some(audience(&mut db, &found.file).await?),
            false => None,
        };
        let reasons = sqlx::query_scalar(
            "SELECT reason FROM drive_halts WHERE link_id=$1 AND closed_at IS NULL ORDER BY id",
        );
        let gaps =
            sqlx::query_as("SELECT reason,detail FROM drive_gaps WHERE link_id=$1 ORDER BY id");
        let owed = sqlx::query_as(
            "SELECT kind,subject,detail FROM drive_owed
             WHERE link_id=$1 AND closed_at IS NULL ORDER BY id",
        );
        Ok(LinkStatus {
            audience,
            state: found.state,
            reasons: reasons.bind(link).fetch_all(&mut *db).await?,
            notices: sqlx::query_scalar(NOTICES)
                .bind(link)
                .fetch_all(&mut *db)
                .await?,
            revision: found.pair.revision,
            drive_revision: found.pair.drive_revision,
            gaps: gaps.bind(link).fetch_all(&mut *db).await?,
            owed: owed.bind(link).fetch_all(&mut *db).await?,
        })
    }

    /// An editor asks for a paused job to be tried again.
    pub async fn retry(&self, actor: &Actor, link: &str) -> Result<(), Error> {
        let mut db = self.pool.acquire().await?;
        let found = self.editable(&mut db, actor, link).await?;
        sqlx::query("UPDATE drive_jobs SET state='done' WHERE link_id=$1 AND state='paused'")
            .bind(&found.id)
            .execute(&mut *db)
            .await?;
        Ok(())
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
        drop(db);
        let mut db = self.begin().await?;
        store::lock_ledger(&mut db, &found.id).await?;
        // A grant that changes from here on differs from what is stored, and
        // stops the link again.
        let refused = if audience(&mut db, &found.file).await? != reviewed {
            Some("the audience changed: review it again")
        } else if !store::lift(&mut db, &found.id, AUDIENCE, self.now()).await? {
            Some("no audience is waiting for review")
        } else {
            None
        };
        if let Some(why) = refused {
            db.rollback().await?;
            return Err(Error::Invalid(why));
        }
        sqlx::query("UPDATE drive_links SET audience=$2 WHERE id=$1")
            .bind(&found.id)
            .bind(reviewed)
            .execute(&mut *db)
            .await?;
        // What came meanwhile was found and not fetched.
        self.queue_pull(&mut db, &found.id).await?;
        self.commit(db, "approve the audience").await
    }

    /// The link, if the actor may read its file. A link that does not exist and
    /// one they may not see answer alike.
    async fn readable(
        &self,
        db: &mut PgConnection,
        actor: &Actor,
        link: &str,
    ) -> Result<Link, Error> {
        actor.verify(&self.pool).await?;
        let found = store::find_link(db, link).await?;
        let found = found.ok_or(aulora_files::Error::Denied)?;
        self.files.head(actor, &found.file).await?;
        Ok(found)
    }

    async fn editable(
        &self,
        db: &mut PgConnection,
        actor: &Actor,
        link: &str,
    ) -> Result<Link, Error> {
        let found = self.readable(db, actor, link).await?;
        if can_export(db, &found.file, &actor.member).await? {
            Ok(found)
        } else {
            Err(aulora_files::Error::Denied.into())
        }
    }
}
