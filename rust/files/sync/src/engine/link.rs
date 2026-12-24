//! Linking a picked file, and what a person may see and do about a link. One
//! authority per workspace, Aulora file and Drive file.

use super::{
    Engine,
    access::{AUDIENCE, audience},
    call::{Budget, point},
    drain::Log,
};
use crate::{
    Call, Drive, Error, Head, RevisionMeta,
    rules::{REQUEST_MS, pull::Content},
    store::{self, Counter, Entry, LinkState, Obs, Source},
};
use aulora_files::{Actor, Attach, Create, Format, Member, ObjectStore, Receipt, Step};
use md5::{Digest, Md5};
use sha2::Sha256;
use sqlx::PgConnection;

/// A file picked in Drive, and where it goes in Aulora.
pub struct Pick {
    pub grant: String,
    pub drive_file: String,
    /// The new Aulora file's ID, or the one already linked.
    pub file: String,
    /// The confirmed readers and editors.
    pub access: Vec<Member>,
}

/// What an editor sees about a link.
#[derive(Clone, Debug)]
pub struct LinkStatus {
    pub state: LinkState,
    pub reason: Option<String>,
    pub notice: Option<String>,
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

/// A stable read of a Drive file before it is linked.
struct Original {
    name: String,
    head: Head,
    listing: Vec<RevisionMeta>,
    bytes: Vec<u8>,
}

/// The link's rows, written with the first revision.
struct NewLink<'a> {
    id: &'a str,
    pick: &'a Pick,
    drive_id: Option<&'a str>,
    original: &'a Original,
    content: Content,
    at: i64,
}

impl NewLink<'_> {
    async fn insert(&self, db: &mut PgConnection, revision: i64) -> Result<(), Error> {
        let audience = audience(db, &self.pick.file).await?;
        sqlx::query(
            "INSERT INTO drive_links(id,workspace,file_id,drive_file_id,grant_id,drive_id,
             audience,pair_revision,pair_drive_revision,pair_md5,pair_size,pair_sha,pair_seq,
             pulled_at,pair_version) SELECT $1,f.workspace,f.id,$3,$4,$5,$6,$7,$8,$9,$10,$11,0,
             $12,$13 FROM files f WHERE f.id=$2",
        )
        .bind(self.id)
        .bind(&self.pick.file)
        .bind(&self.pick.drive_file)
        .bind(&self.pick.grant)
        .bind(self.drive_id)
        .bind(audience)
        .bind(revision)
        .bind(&self.original.head.revision)
        .bind(&self.content.md5)
        .bind(self.content.size as i64)
        .bind(&self.content.sha)
        .bind(self.at)
        .bind(self.original.head.version)
        .execute(&mut *db)
        .await?;
        self.observe(db, revision).await
    }

    /// The history seen now is older than the pair: it goes in before the
    /// head read that confirms the pair (R12).
    async fn observe(&self, db: &mut PgConnection, revision: i64) -> Result<(), Error> {
        let entry = Entry {
            link: self.id,
            source: Source::Link,
            operation: None,
            at: self.at,
            ordered: true,
        };
        for listed in &self.original.listing {
            store::observe(db, entry, &Obs::listed(listed)).await?;
        }
        let head = &self.original.head;
        let confirmed = store::observe(db, entry, &Obs::head(head)).await?;
        sqlx::query("UPDATE drive_links SET pair_seq=$2 WHERE id=$1")
            .bind(self.id)
            .bind(confirmed.seq)
            .execute(&mut *db)
            .await?;
        sqlx::query("UPDATE drive_revisions SET checked=true WHERE link_id=$1")
            .bind(self.id)
            .execute(&mut *db)
            .await?;
        let drive_file = &self.pick.drive_file;
        store::set_imported(db, self.id, drive_file, &head.revision, revision, None).await?;
        let file = &self.pick.file;
        let hold = aulora_files::Hold::CommonBase;
        aulora_files::hold_in(db, file, revision, hold, self.id).await?;
        Ok(())
    }
}

impl Attach for NewLink<'_> {
    fn lock<'a>(&'a self, _: &'a mut PgConnection) -> Step<'a> {
        Box::pin(async { Ok(()) })
    }

    fn record<'a>(&'a self, db: &'a mut PgConnection, receipt: &'a Receipt) -> Step<'a> {
        Box::pin(async move {
            let inserted = self.insert(db, receipt.revision).await;
            inserted.map_err(super::pull::log_error)
        })
    }
}

fn format_of(name: &str) -> Result<Format, Error> {
    let extension = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase());
    extension
        .as_deref()
        .and_then(Format::parse)
        .ok_or(Error::Invalid("only Office files and PDFs can be linked"))
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// Register a grant by its opaque reference.
    pub async fn add_grant(&self, actor: &Actor, reference: &str) -> Result<String, Error> {
        actor.verify(&self.pool).await?;
        let id = self.id();
        let added = sqlx::query(
            "INSERT INTO drive_grants(id,workspace,member,reference)
             SELECT $1,workspace,name,$3 FROM members WHERE name=$2 AND revoked_at IS NULL",
        )
        .bind(&id)
        .bind(&actor.member)
        .bind(reference)
        .execute(&self.pool)
        .await?;
        if added.rows_affected() == 1 {
            Ok(id)
        } else {
            Err(Error::Invalid("unknown member"))
        }
    }

    /// Link a picked file: import the verified original as revision one, or
    /// join the authority that already links this pair.
    pub async fn pick(&self, actor: &Actor, pick: Pick) -> Result<String, Error> {
        actor.verify(&self.pool).await?;
        let reference = sqlx::query_scalar::<_, String>(
            "SELECT reference FROM drive_grants WHERE id=$1 AND member=$2 AND NOT revoked",
        )
        .bind(&pick.grant)
        .bind(&actor.member)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(Error::Invalid("unknown grant"))?;
        if let Some(link) = self.join(actor, &pick, &reference).await? {
            return Ok(link);
        }
        self.create_link(actor, &pick, &reference).await
    }

    /// Two grants picking one pair share one writer: the first one's.
    async fn join(
        &self,
        actor: &Actor,
        pick: &Pick,
        reference: &str,
    ) -> Result<Option<String>, Error> {
        let found = sqlx::query_scalar::<_, String>(
            "SELECT l.id FROM drive_links l JOIN members m ON m.workspace=l.workspace
             WHERE m.name=$1 AND l.file_id=$2 AND l.drive_file_id=$3",
        )
        .bind(&actor.member)
        .bind(&pick.file)
        .bind(&pick.drive_file)
        .fetch_optional(&self.pool)
        .await?;
        let Some(link) = found else { return Ok(None) };
        // Only who may read the file learns of its link, with their own access
        // to the Drive file.
        self.files.head(actor, &pick.file).await?;
        let call = Call {
            grant: reference.to_owned(),
            timeout_ms: REQUEST_MS,
            shared_drive: None,
        };
        let mut db = self.pool.acquire().await?;
        let shared = store::load_link(&mut db, &link).await?.shared();
        drop(db);
        let request = self.drive.metadata(&call, &pick.drive_file, shared);
        self.once(point!("metadata"), request).await?;
        sqlx::query(
            "INSERT INTO drive_link_grants SELECT $1,$2 WHERE NOT EXISTS
             (SELECT FROM drive_links WHERE id=$1 AND grant_id=$2) ON CONFLICT DO NOTHING",
        )
        .bind(&link)
        .bind(&pick.grant)
        .execute(&self.pool)
        .await?;
        Ok(Some(link))
    }

    async fn create_link(
        &self,
        actor: &Actor,
        pick: &Pick,
        reference: &str,
    ) -> Result<String, Error> {
        let (original, drive_id) = self.original(pick, reference).await?;
        let format = format_of(&original.name)?;
        let id = self.id();
        let content = Content {
            sha: Sha256::digest(&original.bytes).to_vec(),
            md5: original.head.md5.clone(),
            size: original.head.size,
        };
        let new = NewLink {
            id: &id,
            pick,
            drive_id: drive_id.as_deref(),
            original: &original,
            content,
            at: self.now(),
        };
        let command = Create {
            file: pick.file.clone(),
            save: format!("link-{id}"),
            epoch: actor.epoch,
            name: original.name.clone(),
            format,
            access: pick.access.clone(),
        };
        self.files
            .create_with(actor, command, &original.bytes, &new)
            .await?;
        self.probe("linked").await;
        Ok(id)
    }

    /// Read the file to link: a log token first, then a head, its bytes and
    /// its history, then the same head again.
    async fn original(
        &self,
        pick: &Pick,
        reference: &str,
    ) -> Result<(Original, Option<String>), Error> {
        let mut call = Call {
            grant: reference.to_owned(),
            timeout_ms: REQUEST_MS,
            shared_drive: None,
        };
        let meta = self.metadata_of(&mut call, &pick.drive_file).await?;
        if meta.google_native || meta.trashed {
            return Err(Error::Invalid("this Drive file cannot be linked"));
        }
        call.shared_drive = meta.drive_id.clone();
        self.first_token(pick, reference, meta.drive_id.as_deref())
            .await?;
        let shared = meta.drive_id.is_some();
        for _ in 0..3 {
            let request = self.drive.head(&call, &pick.drive_file, shared);
            let before = self.once(point!("head"), request).await?;
            let listing = self.list_all(&call, &pick.drive_file).await?;
            let size = before.size;
            if size > self.files.max_bytes() as u64 {
                return Err(Error::Invalid("file is too large"));
            }
            let download = Call {
                timeout_ms: crate::rules::send_timeout(size),
                ..call.clone()
            };
            let max = usize::try_from(size).map_err(|_| Error::Invalid("file is too large"))?;
            let request = self
                .drive
                .download(&download, &pick.drive_file, shared, max);
            let bytes = self.once(point!("download"), request).await?;
            let request = self.drive.head(&call, &pick.drive_file, shared);
            let head = self.once(point!("head"), request).await?;
            let same = head.revision == before.revision && head.md5 == before.md5;
            if same && md5_hex(&bytes) == head.md5 && bytes.len() as u64 == head.size {
                let original = Original {
                    name: meta.name,
                    head,
                    listing,
                    bytes,
                };
                return Ok((original, meta.drive_id));
            }
        }
        Err(Error::Invalid("the Drive file kept changing"))
    }

    /// `files.get` for linking. Whether the file is on a shared drive is what
    /// is being asked, so it is asked with the parameter.
    async fn metadata_of(
        &self,
        call: &mut Call,
        drive_file: &str,
    ) -> Result<crate::Metadata, Error> {
        let request = self.drive.metadata(call, drive_file, true);
        Ok(self.once(point!("metadata"), request).await?)
    }

    async fn list_all(&self, call: &Call, file: &str) -> Result<Vec<RevisionMeta>, Error> {
        let mut listing: Vec<RevisionMeta> = Vec::new();
        let mut page = None;
        loop {
            let request = self.drive.list_revisions(call, file, page.as_deref());
            let found = self.once(point!("list revisions"), request).await?;
            listing.extend(found.revisions);
            page = found.next;
            if page.is_none() {
                return Ok(listing);
            }
        }
    }

    /// A log's token is taken before its linked IDs are first read.
    async fn first_token(
        &self,
        pick: &Pick,
        reference: &str,
        drive_id: Option<&str>,
    ) -> Result<(), Error> {
        let log = Log {
            grant: pick.grant.clone(),
            reference: reference.to_owned(),
            name: drive_id.unwrap_or("user").to_owned(),
        };
        let budget = Budget {
            job: 0,
            counter: Counter::Probe,
            deadline: 0,
        };
        let token = self.start_token(&log, budget).await?;
        sqlx::query("INSERT INTO drive_cursors VALUES ($1,$2,$3) ON CONFLICT DO NOTHING")
            .bind(&log.grant)
            .bind(&log.name)
            .bind(token)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn status(&self, actor: &Actor, link: &str) -> Result<LinkStatus, Error> {
        let mut db = self.pool.acquire().await?;
        let found = store::load_link(&mut db, link).await?;
        self.files.head(actor, &found.file).await?;
        let gaps =
            sqlx::query_as("SELECT reason,detail FROM drive_gaps WHERE link_id=$1 ORDER BY id")
                .bind(link)
                .fetch_all(&mut *db)
                .await?;
        let owed = sqlx::query_as(
            "SELECT kind,subject,detail FROM drive_owed WHERE link_id=$1 ORDER BY id",
        )
        .bind(link)
        .fetch_all(&mut *db)
        .await?;
        let editor = super::access::can_export(&mut db, &found.file, &actor.member).await?;
        let audience = match editor {
            true => Some(audience(&mut db, &found.file).await?),
            false => None,
        };
        Ok(LinkStatus {
            audience,
            state: found.state,
            reason: found.reason,
            notice: found.notice,
            revision: found.pair.revision,
            drive_revision: found.pair.drive_revision,
            gaps,
            owed,
        })
    }

    /// An editor asks for a paused push to be tried again.
    pub async fn retry(&self, actor: &Actor, link: &str) -> Result<(), Error> {
        let found = self.editable(actor, link).await?;
        sqlx::query("UPDATE drive_jobs SET state='done' WHERE link_id=$1 AND state='paused'")
            .bind(&found)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// An editor lets sync go on with the audience they reviewed, as `status`
    /// gave it. Refused if it has changed since. A block that was there before
    /// stays.
    pub async fn approve_audience(
        &self,
        actor: &Actor,
        link: &str,
        reviewed: &str,
    ) -> Result<(), Error> {
        let id = self.editable(actor, link).await?;
        let mut db = self.begin().await?;
        let file = store::load_link(&mut db, &id).await?.file;
        if audience(&mut db, &file).await? != reviewed {
            return Err(Error::Invalid("the audience changed: review it again"));
        }
        // A grant that changes from here on differs from what is stored, and
        // stops the link again.
        let approved = sqlx::query(
            "UPDATE drive_links SET audience=$3, reason=blocked_by,
             status=CASE WHEN blocked_by IS NULL THEN 'active' ELSE 'blocked' END
             WHERE id=$1 AND reason=$2",
        )
        .bind(&id)
        .bind(AUDIENCE)
        .bind(reviewed)
        .execute(&mut *db)
        .await?;
        if approved.rows_affected() == 0 {
            return Err(Error::Invalid("no audience is waiting for review"));
        }
        self.commit(db, "approve the audience").await
    }

    /// The link's ID, if the actor may edit its file.
    async fn editable(&self, actor: &Actor, link: &str) -> Result<String, Error> {
        let mut db = self.pool.acquire().await?;
        let found = store::load_link(&mut db, link).await?;
        self.files.head(actor, &found.file).await?;
        if super::access::can_export(&mut db, &found.file, &actor.member).await? {
            Ok(found.id)
        } else {
            Err(aulora_files::Error::Denied.into())
        }
    }
}

pub(crate) fn md5_hex(bytes: &[u8]) -> String {
    Md5::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
