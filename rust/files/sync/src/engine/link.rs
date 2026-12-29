//! Linking a picked file. One authority per workspace, Aulora file and Drive
//! file.

use super::{
    Engine,
    call::{Budget, Held, point},
    drain::Log,
    observe::{contradiction, take},
};
use crate::{
    Call, Drive, Error, Head, RevisionMeta,
    rules::{
        REQUEST_MS,
        account::{before, readable},
        pull::Content,
    },
    store::{self, Counter, Entry, Obs, Source},
};
use aulora_files::{Actor, Attach, Create, Format, Host, Member, ObjectStore, Receipt, Step};
use sqlx::PgConnection;

/// Of a history, before a file is linked, with up to 1,000 versions on each. Somebody waits for
/// it, so a list that never ends must not go on for ever.
const PAGES: usize = 100;

/// A file picked in Drive, and where it goes in Aulora.
pub struct Pick {
    pub grant: String,
    pub drive_file: String,
    /// The new Aulora file's ID, or the one already linked.
    pub file: String,
    /// The confirmed readers and editors.
    pub access: Vec<Member>,
}

/// A stable read of a Drive file before it is linked.
pub(crate) struct Original {
    pub name: String,
    pub head: Head,
    pub listing: Vec<RevisionMeta>,
    pub bytes: Vec<u8>,
    /// Every other answer, those of abandoned attempts first.
    seen: Vec<Obs>,
}

/// The link's rows, written with the first revision.
pub(crate) struct NewLink<'a> {
    pub host: &'a dyn Host,
    pub id: &'a str,
    pub pick: &'a Pick,
    pub drive_id: Option<&'a str>,
    /// For a conflicted copy: the link of its original, and the audience that somebody has agreed
    /// to for that one. The copy never gets another, whoever may read the file by now.
    pub copy_of: Option<(&'a str, &'a str)>,
    pub owner: &'a str,
    pub original: &'a Original,
    pub content: Content,
    pub at: i64,
}

impl NewLink<'_> {
    pub(crate) async fn insert(&self, db: &mut PgConnection, revision: i64) -> Result<(), Error> {
        // A disconnect takes the same row: it has this link, or this has the news.
        let live = "SELECT NOT revoked FROM drive_grants WHERE id=$1 FOR SHARE";
        let live: bool = sqlx::query_scalar(live)
            .bind(&self.pick.grant)
            .fetch_one(&mut *db)
            .await?;
        if !live {
            return Err(Error::Invalid("the grant was disconnected"));
        }
        // The bytes took a while, and by now somebody else may manage the workspace.
        let audience = match self.copy_of {
            Some((_, agreed)) => agreed.to_owned(),
            None if self.host.agrees(db, &self.pick.file, self.owner).await? => {
                self.host.audience(db, &self.pick.file).await?
            }
            None => return Err(aulora_files::Error::Denied.into()),
        };
        sqlx::query(
            "INSERT INTO drive_links(id,workspace,file_id,drive_file_id,grant_id,drive_id,
             audience,pair_revision,pair_drive_revision,pair_md5,pair_size,pair_sha,pulled_at,
             pair_version,copy_of,owner) SELECT $1,f.workspace,f.id,$3,$4,$5,$6,$7,$8,$9,$10,$11,
             $12,$13,$14,$15 FROM files f WHERE f.id=$2",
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
        .bind(self.copy_of.map(|(original, _)| original))
        .bind(self.owner)
        .execute(&mut *db)
        .await?;
        self.observe(db, revision).await
    }

    /// The history that is there now, the head, and whatever else was seen on
    /// the way. What the listing shows with a time after the original's is not
    /// taken for history (R12).
    async fn observe(&self, db: &mut PgConnection, revision: i64) -> Result<(), Error> {
        let entry = Entry {
            link: self.id,
            source: Source::Link,
            operation: None,
            at: self.at,
            ordered: true,
            by_seq: false,
            still_gone: false,
        };
        let (head, listing) = (&self.original.head, &self.original.listing);
        let drive_file = &self.pick.drive_file;
        let listed = listing.iter().map(Obs::listed);
        for obs in self.original.seen.iter().cloned().chain(listed) {
            let recorded = store::observe(db, entry, &obs).await?;
            if recorded.contradicts {
                contradiction(db, entry, &obs.revision).await?;
            }
        }
        let time = |id: &str| {
            let found = listing.iter().find(|r| r.id == id);
            found.map(|r| r.modified_time.as_str())
        };
        let original = time(&head.revision);
        let known = original.is_some_and(readable);
        // Of what was head on the way, its version says more than its time.
        let was_head = |id: &str| {
            let mut heads = self.original.seen.iter().filter(|o| o.version.is_some());
            heads.any(|o| o.revision == id)
        };
        let there = |r: &&RevisionMeta| {
            known
                && !was_head(&r.id)
                && readable(&r.modified_time)
                && !before(original, Some(&r.modified_time))
        };
        let history: Vec<String> = listing.iter().filter(there).map(|r| r.id.clone()).collect();
        store::mark_linked(db, self.id, &history).await?;
        take(db, entry, &[Obs::head(head)]).await?;
        store::set_imported(db, self.id, drive_file, &head.revision, revision, None).await?;
        store::account(db, self.id, self.at).await?;
        store::note_history(db, self.id, listing, self.at).await?;
        sqlx::query("UPDATE drive_revisions SET checked=true WHERE link_id=$1")
            .bind(self.id)
            .execute(&mut *db)
            .await?;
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
        .filter(|format| format.document().is_some())
        .ok_or(Error::Invalid("only Office files and PDFs can be linked"))
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// Register a grant by its opaque reference. Drive itself says whose it is, and
    /// an account that another member has connected is theirs.
    pub async fn add_grant(&self, actor: &Actor, reference: &str) -> Result<String, Error> {
        self.files.verify(actor).await?;
        let account = self.account_of(reference).await?;
        let id = self.id();
        let mut db = self.begin().await?;
        let workspace = self.files.host().live(&mut db, actor, true).await?;
        let mine = sqlx::query_scalar::<_, String>(
            "INSERT INTO drive_accounts AS a VALUES ($1,$2,$3) ON CONFLICT (account)
             DO UPDATE SET at=a.at RETURNING member",
        )
        .bind(&account.id)
        .bind(&actor.member)
        .bind(self.now())
        .fetch_one(&mut *db)
        .await?;
        if mine != actor.member {
            db.rollback().await?;
            return Err(Error::Invalid("another member uses this Drive account"));
        }
        sqlx::query(
            "INSERT INTO drive_grants(id,workspace,member,reference,account,address)
             VALUES ($1,$6,$2,$3,$4,$5)",
        )
        .bind(&id)
        .bind(&actor.member)
        .bind(reference)
        .bind(&account.id)
        .bind(&account.address)
        .bind(workspace)
        .execute(&mut *db)
        .await?;
        self.commit(db, "add the grant").await?;
        Ok(id)
    }

    /// Link a picked file: import the verified original as revision one, or
    /// join the authority that already links this pair.
    pub async fn pick(&self, actor: &Actor, pick: Pick) -> Result<String, Error> {
        self.files.verify(actor).await?;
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
        let mut db = self.pool.acquire().await?;
        let workspace = self.files.host().live(&mut db, actor, false).await?;
        let found = sqlx::query_scalar::<_, String>(
            "SELECT id FROM drive_links WHERE workspace=$1 AND file_id=$2 AND drive_file_id=$3",
        )
        .bind(workspace)
        .bind(&pick.file)
        .bind(&pick.drive_file)
        .fetch_optional(&mut *db)
        .await?;
        drop(db);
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
        let there = store::load_link(&mut db, &link).await?;
        drop(db);
        if there.ended {
            // The answer to a repeat, and nothing more.
            return Ok(Some(link));
        }
        let request = self.drive.metadata(&call, &pick.drive_file, there.shared());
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
        // Drive takes names that the log does not.
        let name = aulora_files::fitting_name(&original.name);
        let format = format_of(&name)?;
        let id = self.id();
        let content = Content {
            sha: self.files.digests().content(&original.bytes),
            md5: original.head.md5.clone(),
            size: original.head.size,
        };
        let new = NewLink {
            host: self.files.host(),
            id: &id,
            pick,
            drive_id: drive_id.as_deref(),
            copy_of: None,
            owner: &actor.member,
            original: &original,
            content,
            at: self.now(),
        };
        let command = Create {
            file: pick.file.clone(),
            save: format!("link-{id}"),
            epoch: actor.epoch,
            name,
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
    pub(crate) async fn original(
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
        // An attempt that is given up may have shown what the next one does not.
        let mut seen = Vec::new();
        for _ in 0..3 {
            let request = self.drive.head(&call, &pick.drive_file, shared);
            let before = self.once(point!("head"), request).await?;
            seen.push(Obs::head(&before));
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
            if same && self.drive.of(&bytes) == head.md5 && bytes.len() as u64 == head.size {
                let original = Original {
                    name: meta.name,
                    head,
                    listing,
                    bytes,
                    seen,
                };
                return Ok((original, meta.drive_id));
            }
            seen.extend(listing.iter().map(Obs::listed));
            seen.push(Obs::head(&head));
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
        for _ in 0..PAGES {
            let request = self.drive.list_revisions(call, file, page.as_deref());
            let found = self.once(point!("list revisions"), request).await?;
            listing.extend(found.revisions);
            page = found.next;
            if page.is_none() {
                return Ok(listing);
            }
        }
        Err(Error::Invalid("Drive's history of this file is too long"))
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
            claim: Held::Nothing,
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
}
