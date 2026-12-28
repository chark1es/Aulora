//! Pull the current head without pinning: head read, bytes, head read again,
//! then classification against the common pair.

use super::{
    Engine, Planted,
    access::barred,
    drain::download_context,
    link::md5_hex,
    observe::About,
    worker::{Claim, Outcome},
};
use crate::{
    Drive, Error, Head,
    engine::call::point,
    rules::{
        PUSH_DEADLINE_MS,
        budget::Phase,
        pull::{self, Action, Content, Order, Pair},
    },
    store::{self, JobKind, Link, LinkState, NewJob, Source},
};
use aulora_files::{Attach, Capture, Hold, Holder, Import, ObjectStore, Receipt, Step};
use sha2::{Digest, Sha256};
use sqlx::PgConnection;

/// Reads of an unstable or lagging head before the pull pauses.
const ATTEMPTS: u32 = 5;

enum Pulled {
    Finished,
    Again(&'static str),
}

/// A stable head and its bytes.
struct Remote {
    head: Head,
    bytes: Vec<u8>,
    content: Content,
}

/// What an import's transaction writes besides the revision.
struct Imported<'a> {
    link: &'a Link,
    generation: i64,
    remote: &'a Remote,
    at: i64,
    /// Beside the head whatever the log's head is: the sides differ already, or
    /// this is a copy, whose edits are never taken over by themselves.
    beside: bool,
    /// True only for a planted bug.
    by_seq: bool,
}

impl Imported<'_> {
    async fn write(&self, db: &mut PgConnection, receipt: &Receipt) -> Result<(), Error> {
        let link = self.link;
        let drive = &self.remote.head.revision;
        let revision = receipt.revision;
        store::set_imported(db, &link.id, &link.drive_file, drive, revision, None).await?;
        let side = Pair {
            revision,
            drive_revision: drive.clone(),
            content: self.remote.content.clone(),
        };
        if self.beside || receipt.is_sibling() {
            // Both sides changed: the pair stays as it is until a person decides.
            let missing = Error::Invalid("an edit kept beside the head opens a branch");
            let conflict = receipt.conflict.ok_or(missing)?;
            store::diverge(db, link, conflict, &side, self.remote.head.version, self.at).await?;
            if link.copy_of.is_none() {
                queue_copy(db, &link.id, self.at).await?;
            }
        } else {
            move_pair(db, link, &side, self.remote.head.version).await?;
        }
        if !self.by_seq {
            store::settle(db, &link.id, self.at).await?;
        }
        Ok(())
    }
}

impl Attach for Imported<'_> {
    fn lock<'a>(&'a self, db: &'a mut PgConnection) -> Step<'a> {
        Box::pin(async move {
            let now = store::lock_link(db, &self.link.id, self.generation)
                .await
                .map_err(log_error)?;
            // Whoever may read the file, and whether the grant may be used, can
            // change while the bytes come. The next attempt says what did.
            let refused = barred(db, &now).await.map_err(log_error)?;
            let halted = now.state == LinkState::Stopped;
            let side = |link: &Link| link.against().0.drive_revision.clone();
            let moved = side(&now) != side(self.link);
            if halted || refused.is_some() || moved {
                return Err(aulora_files::Error::Moved);
            }
            Ok(())
        })
    }

    fn record<'a>(&'a self, db: &'a mut PgConnection, receipt: &'a Receipt) -> Step<'a> {
        Box::pin(async move { self.write(db, receipt).await.map_err(log_error) })
    }
}

pub(crate) fn log_error(error: Error) -> aulora_files::Error {
    match error {
        Error::Db(e) => aulora_files::Error::Db(e),
        Error::Files(e) => e,
        Error::Stale => aulora_files::Error::Moved,
        _ => aulora_files::Error::Invalid("the link's rows could not be written"),
    }
}

/// Have a copy made, or an earlier one taken up again.
pub(crate) async fn queue_copy(db: &mut PgConnection, link: &str, at: i64) -> Result<(), Error> {
    let job = NewJob {
        kind: JobKind::Copy,
        link,
        session: None,
        not_before: at,
        deadline: at + PUSH_DEADLINE_MS,
        queued: None,
    };
    store::enqueue(db, job).await
}

/// Move the common pair and the hold that keeps its base's bytes. The caller
/// holds the file's head and the link row.
pub(crate) async fn move_pair(
    db: &mut PgConnection,
    link: &Link,
    pair: &Pair,
    version: i64,
) -> Result<(), Error> {
    aulora_files::release_in(db, &link.file, Hold::CommonBase, &link.id).await?;
    aulora_files::hold_in(db, &link.file, pair.revision, Hold::CommonBase, &link.id).await?;
    store::set_pair(db, &link.id, pair, version).await
}

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// Whether a push of this link may still have to be judged from its own
    /// session. Until then nothing else reads meaning into what it left.
    pub(crate) async fn unjudged_push(&self, link: &str) -> Result<bool, Error> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM drive_pushes p JOIN drive_jobs j ON j.operation=p.operation
             WHERE p.link_id=$1 AND p.phase IN ('sending','completed') AND j.state='queued')",
        )
        .bind(link)
        .fetch_one(&self.pool)
        .await?)
    }

    pub(crate) async fn run_pull(&self, claim: &Claim) -> Result<Outcome, Error> {
        let link = &claim.link;
        if link.state == LinkState::Stopped {
            return Ok(Outcome::Done);
        }
        if self.unjudged_push(&link.id).await? {
            return Ok(Outcome::Again(self.now() + 1000));
        }
        if self.now() > claim.job.deadline {
            return Ok(Outcome::Paused("the pull's deadline passed".into()));
        }
        let budget = claim.budget(Phase::Job);
        if let Some(why) = self.refusal(link, budget, false).await? {
            self.stop(claim, why).await?;
            return Ok(Outcome::Done);
        }
        let mut last = "";
        for attempt in 0..ATTEMPTS {
            match self.pull_once(claim).await? {
                Pulled::Finished => return Ok(Outcome::Done),
                Pulled::Again(why) => last = why,
            }
            self.time.sleep(250 << attempt).await;
        }
        Ok(Outcome::Paused(last.into()))
    }

    async fn pull_once(&self, claim: &Claim) -> Result<Pulled, Error> {
        let link = &claim.link;
        let budget = claim.budget(Phase::Job);
        let mut db = self.pool.acquire().await?;
        let now = store::load_link(&mut db, &link.id).await?;
        if now.state == LinkState::Stopped {
            return Ok(Pulled::Finished);
        }
        if let Some(why) = barred(&mut db, &now).await? {
            self.stop(claim, why).await?;
            return Ok(Pulled::Finished);
        }
        drop(db);
        let (first, recorded) = self.read_head(link, budget, Source::HeadRead, None).await?;
        if self.history_matters(&link.id).await? {
            self.traverse(link, budget, About::default()).await?;
        }
        if self.match_digests(claim, None).await? {
            return Ok(Pulled::Finished);
        }
        match self.order_of(link, &first, recorded.seq).await? {
            Order::Stale => return Ok(Pulled::Again("Drive shows an older state")),
            Order::Contradiction => return Ok(Pulled::Again("one version with two heads")),
            Order::Current => {}
        }
        let (pair, _) = link.against();
        if first.revision == pair.drive_revision
            && first.md5 == pair.content.md5
            && first.size == pair.content.size
        {
            return self.left_behind(claim).await;
        }
        if self.regressed(link, &first.revision).await? {
            let why = "the Drive head went back to an older revision";
            self.stop(claim, why).await?;
            return Ok(Pulled::Finished);
        }
        if first.size > self.files.max_bytes() as u64 {
            let why = "the Drive content was refused: file is too large";
            self.stop(claim, why).await?;
            return Ok(Pulled::Finished);
        }
        let Some(remote) = self.stable_bytes(claim, first).await? else {
            return Ok(Pulled::Again("the Drive file kept changing"));
        };
        self.apply(claim, remote).await
    }

    /// The head is still the pair's. Whatever else was seen is left behind, on
    /// record; while Drive may only be slow to show it as head, look again.
    async fn left_behind(&self, claim: &Claim) -> Result<Pulled, Error> {
        if self.by_seq() {
            return Ok(Pulled::Finished);
        }
        let (mut db, link) = self.fenced(claim).await?;
        let doubt = store::settle(&mut db, &link.id, self.now()).await?;
        self.commit(db, "settle what a pull left behind").await?;
        Ok(match doubt {
            true => Pulled::Again("Drive lists a revision that is not its head yet"),
            false => Pulled::Finished,
        })
    }

    /// A watched link's history is read too: a late completion may sit behind a
    /// newer head (L3). So is one with a revision left to explain, for the times.
    async fn history_matters(&self, link: &str) -> Result<bool, Error> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM drive_sessions WHERE link_id=$1) OR EXISTS
             (SELECT FROM drive_owed WHERE link_id=$1 AND kind='revision' AND closed_at IS NULL)",
        )
        .bind(link)
        .fetch_one(&self.pool)
        .await?)
    }

    pub(crate) async fn order_of(
        &self,
        link: &Link,
        head: &Head,
        seq: i64,
    ) -> Result<Order, Error> {
        let mut db = self.pool.acquire().await?;
        let newest = store::newest_head(&mut db, &link.id, seq).await?;
        let seen = pull::Seen {
            version: head.version,
            revision: head.revision.clone(),
            md5: head.md5.clone(),
        };
        Ok(pull::order(newest.as_ref(), &seen))
    }

    /// A head that the log already holds under another pair is one Drive went
    /// back to, which an import would not bring again.
    async fn regressed(&self, link: &Link, revision: &str) -> Result<bool, Error> {
        let mut db = self.pool.acquire().await?;
        let known = store::known_revision(&mut db, &link.id, revision).await?;
        Ok(known.is_some_and(|k| {
            (k.imported.is_some() || k.attributed_to.is_some())
                && revision != link.against().0.drive_revision
        }))
    }

    /// The bytes of `first`, if a second head read still names it and they have
    /// its MD5. Never pins.
    async fn stable_bytes(&self, claim: &Claim, first: Head) -> Result<Option<Remote>, Error> {
        let link = &claim.link;
        let budget = claim.budget(Phase::Job);
        let max = usize::try_from(first.size).map_err(|_| Error::Invalid("file is too large"))?;
        let call = download_context(link, first.size);
        let bytes = self
            .call(budget, point!("download"), || {
                self.drive
                    .download(&call, &link.drive_file, link.shared(), max)
            })
            .await?;
        if self.planted(Planted::TrustFirstRead) {
            let content = Content {
                sha: Sha256::digest(&bytes).to_vec(),
                md5: first.md5.clone(),
                size: first.size,
            };
            return Ok(Some(Remote {
                head: first,
                bytes,
                content,
            }));
        }
        let (second, _) = self.read_head(link, budget, Source::HeadRead, None).await?;
        let same = second.revision == first.revision && second.md5 == first.md5;
        if !same || md5_hex(&bytes) != first.md5 || bytes.len() as u64 != first.size {
            return Ok(None);
        }
        let content = Content {
            sha: Sha256::digest(&bytes).to_vec(),
            md5: first.md5.clone(),
            size: first.size,
        };
        Ok(Some(Remote {
            head: second,
            bytes,
            content,
        }))
    }

    /// The Aulora head's content, as classification compares it.
    pub(crate) async fn local(
        &self,
        holder: &Holder,
        link: &Link,
    ) -> Result<(i64, Content), Error> {
        let head = self.files.head_for(holder, &link.file).await?;
        if head.id == link.pair.revision {
            return Ok((head.id, link.pair.content.clone()));
        }
        let bytes = self.bytes_of(holder, &link.file, head.id).await?;
        let content = Content {
            sha: head.digest,
            md5: md5_hex(&bytes),
            size: bytes.len() as u64,
        };
        Ok((head.id, content))
    }

    async fn apply(&self, claim: &Claim, remote: Remote) -> Result<Pulled, Error> {
        let link = &claim.link;
        let holder = Holder::new(&link.holder);
        if link.divergence.is_some() || link.copy_of.is_some() {
            return self.apply_beside(claim, &holder, &remote).await;
        }
        let (local_head, local) = self.local(&holder, link).await?;
        let drive = &remote.head.revision;
        let action = pull::classify(&link.pair, local_head, &local, drive, &remote.content);
        match action {
            Action::Unchanged => return self.left_behind(claim).await,
            Action::Contradiction => {
                let why = "G7: the pair's own revision returned other bytes";
                self.stop(claim, why).await?;
                return Ok(Pulled::Finished);
            }
            Action::SameAsPair => {
                let moved = self.converge(claim, &remote, link.pair.revision).await?;
                if !moved {
                    return Ok(Pulled::Again("the link changed during the pull"));
                }
            }
            Action::Converged => {
                if !self.converge(claim, &remote, local_head).await? {
                    return Ok(Pulled::Again("the link changed during the pull"));
                }
            }
            Action::Import | Action::Diverged => {
                let done = self.import(claim, &holder, &remote).await?;
                if !matches!(done, Pulled::Finished) {
                    return Ok(done);
                }
            }
        }
        // The pair moved, and something listed may be newer still: once more.
        let mut db = self.pool.acquire().await?;
        if store::has_halt(&mut db, &link.id, store::DOUBT).await? {
            self.queue_pull(&mut db, &link.id).await?;
        }
        Ok(Pulled::Finished)
    }

    /// Both sides hold these bytes already: only the pair moves. False if the
    /// link may not go on any more.
    async fn converge(&self, claim: &Claim, remote: &Remote, aulora: i64) -> Result<bool, Error> {
        let link = &claim.link;
        let mut db = self.begin().await?;
        aulora_files::release_in(&mut db, &link.file, Hold::CommonBase, &link.id).await?;
        aulora_files::hold_in(&mut db, &link.file, aulora, Hold::CommonBase, &link.id).await?;
        let now = store::lock_link(&mut db, &link.id, claim.generation).await?;
        if now.state == LinkState::Stopped || barred(&mut db, &now).await?.is_some() {
            db.rollback().await?;
            return Ok(false);
        }
        let drive = &remote.head.revision;
        store::set_imported(&mut db, &link.id, &link.drive_file, drive, aulora, None).await?;
        let pair = Pair {
            revision: aulora,
            drive_revision: drive.clone(),
            content: remote.content.clone(),
        };
        store::set_pair(&mut db, &link.id, &pair, remote.head.version).await?;
        if !self.by_seq() {
            store::settle(&mut db, &link.id, self.now()).await?;
        }
        self.commit(db, "move the pair").await?;
        Ok(true)
    }

    /// Through the log's guarded commit, once for each remote revision.
    async fn import(
        &self,
        claim: &Claim,
        holder: &Holder,
        remote: &Remote,
    ) -> Result<Pulled, Error> {
        let link = &claim.link;
        let identity = format!("{}\0{}\0{}", link.id, link.drive_file, remote.head.revision);
        let hash: String = Sha256::digest(identity)[..20]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let command = Import {
            file: link.file.clone(),
            save: format!("sync:{hash}"),
            link: link.id.clone(),
            drive_file: link.drive_file.clone(),
            remote_revision: remote.head.revision.clone(),
            base: link.pair.revision,
        };
        let attach = Imported {
            link,
            generation: claim.generation,
            remote,
            at: self.now(),
            beside: false,
            by_seq: self.by_seq(),
        };
        self.probe("import").await;
        let done = self
            .files
            .import(holder, command, &remote.bytes, &attach)
            .await;
        self.imported(claim, done).await
    }

    /// Drive's side moved while the sides differ, or somebody edited a copy. The
    /// edit goes on Drive's branch, and a person decides.
    async fn apply_beside(
        &self,
        claim: &Claim,
        holder: &Holder,
        remote: &Remote,
    ) -> Result<Pulled, Error> {
        let link = &claim.link;
        let (side, _) = link.against();
        if link
            .divergence
            .as_ref()
            .is_some_and(|d| d.delivered.is_some())
        {
            return Ok(Pulled::Again("a resolution is on its way to Drive"));
        }
        if remote.content == side.content {
            return self.same_side(claim, remote).await;
        }
        let identity = format!("{}\0{}\0{}", link.id, link.drive_file, remote.head.revision);
        let hash: String = Sha256::digest(identity)[..20]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let attach = Imported {
            link,
            generation: claim.generation,
            remote,
            at: self.now(),
            beside: true,
            by_seq: self.by_seq(),
        };
        self.probe("import").await;
        let done = if link.copy_of.is_some() {
            // Never on the way to the head, even if nobody has saved since.
            let command = Capture {
                file: link.file.clone(),
                save: format!("capture:copy:{hash}"),
                link: link.id.clone(),
                drive_file: link.drive_file.clone(),
                remote_revision: remote.head.revision.clone(),
                branch: format!("copy:{}", link.id),
                base: link.pair.revision,
                after: link.divergence.as_ref().map(|d| d.side.revision),
            };
            let files = &self.files;
            files.capture(holder, command, &remote.bytes, &attach).await
        } else {
            let command = Import {
                file: link.file.clone(),
                save: format!("sync:{hash}"),
                link: link.id.clone(),
                drive_file: link.drive_file.clone(),
                remote_revision: remote.head.revision.clone(),
                base: side.revision,
            };
            let files = &self.files;
            files.import(holder, command, &remote.bytes, &attach).await
        };
        self.imported(claim, done).await
    }

    /// Drive wrote the bytes that its side had already.
    async fn same_side(&self, claim: &Claim, remote: &Remote) -> Result<Pulled, Error> {
        let Some(divergence) = &claim.link.divergence else {
            let aulora = claim.link.pair.revision;
            return Ok(match self.converge(claim, remote, aulora).await? {
                true => Pulled::Finished,
                false => Pulled::Again("the link changed during the pull"),
            });
        };
        let (mut db, link) = self.fenced(claim).await?;
        let (drive, version) = (&remote.head.revision, remote.head.version);
        let same = link.divergence.as_ref().is_some_and(|d| {
            d.delivered.is_none() && d.side.drive_revision == divergence.side.drive_revision
        });
        if !same || link.state == LinkState::Stopped {
            db.rollback().await?;
            return Ok(Pulled::Again("the link changed during the pull"));
        }
        let aulora = divergence.side.revision;
        store::set_imported(&mut db, &link.id, &link.drive_file, drive, aulora, None).await?;
        store::rename_side(&mut db, divergence.id, drive, version).await?;
        store::settle(&mut db, &link.id, self.now()).await?;
        self.commit(db, "move Drive's side").await?;
        Ok(Pulled::Finished)
    }

    /// What came of a commit in the log.
    async fn imported(
        &self,
        claim: &Claim,
        done: Result<Receipt, aulora_files::Error>,
    ) -> Result<Pulled, Error> {
        self.probe("imported").await;
        match done {
            Ok(_) => Ok(Pulled::Finished),
            Err(aulora_files::Error::Moved) => {
                Ok(Pulled::Again("the link changed during the pull"))
            }
            Err(aulora_files::Error::Invalid(why)) => {
                let why = format!("the Drive content was refused: {why}");
                self.stop(claim, &why).await?;
                Ok(Pulled::Finished)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// A revision's verified bytes, read with the holder's own access.
    pub(crate) async fn bytes_of(
        &self,
        holder: &Holder,
        file: &str,
        revision: i64,
    ) -> Result<Vec<u8>, Error> {
        let mut stream = self.files.bytes_for(holder, file, revision).await?;
        let mut bytes = Vec::new();
        while let Some(chunk) = stream.next().await? {
            bytes.extend_from_slice(chunk);
        }
        Ok(bytes)
    }
}
