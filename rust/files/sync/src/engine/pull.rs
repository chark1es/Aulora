//! Pull the current head without pinning: head read, bytes, head read again,
//! then classification against the common pair.

use super::{
    Engine, Planted,
    drain::download_context,
    link::md5_hex,
    worker::{Claim, Outcome},
};
use crate::{
    Drive, Error, Head,
    engine::call::point,
    rules::{
        budget::Phase,
        proof::Bound,
        pull::{self, Action, Content, Order, Pair},
    },
    store::{self, Link, LinkState, Source},
};
use aulora_files::{Attach, Hold, Holder, Import, ObjectStore, Receipt, Step};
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
    /// What was committed before the second head read was asked for, and the
    /// version it gave.
    bound: Bound,
}

/// What an import's transaction writes besides the revision.
struct Imported<'a> {
    link: &'a Link,
    generation: i64,
    remote: &'a Remote,
    at: i64,
}

impl Imported<'_> {
    async fn write(&self, db: &mut PgConnection, receipt: &Receipt) -> Result<(), Error> {
        let link = self.link;
        let drive = &self.remote.head.revision;
        let revision = receipt.revision;
        store::set_imported(db, &link.id, &link.drive_file, drive, revision, None).await?;
        if receipt.is_sibling() {
            // Both sides changed: the pair stays frozen (slice 4 delivers).
            let why = "diverged: the Drive edit is kept beside the Aulora head";
            store::halt(db, &link.id, LinkState::Stopped, why).await?;
            let detail = serde_json::json!({
                "aulora_base": link.pair.revision, "aulora_head": receipt.head,
                "drive_branch": revision, "drive_revision": drive,
            })
            .to_string();
            return store::owe(db, &link.id, "delivery", drive, &detail, self.at).await;
        }
        let pair = Pair {
            revision,
            drive_revision: drive.clone(),
            content: self.remote.content.clone(),
        };
        move_pair(db, link, &pair, self.remote.bound).await
    }
}

impl Attach for Imported<'_> {
    fn lock<'a>(&'a self, db: &'a mut PgConnection) -> Step<'a> {
        Box::pin(async move {
            let now = store::lock_link(db, &self.link.id, self.generation)
                .await
                .map_err(log_error)?;
            if now.pair.revision != self.link.pair.revision {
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

/// Move the common pair and the hold that keeps its base's bytes. The caller
/// holds the file's head and the link row.
pub(crate) async fn move_pair(
    db: &mut PgConnection,
    link: &Link,
    pair: &Pair,
    bound: Bound,
) -> Result<(), Error> {
    aulora_files::release_in(db, &link.file, Hold::CommonBase, &link.id).await?;
    aulora_files::hold_in(db, &link.file, pair.revision, Hold::CommonBase, &link.id).await?;
    store::set_pair(db, &link.id, pair, bound).await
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
            self.stop(link, claim.generation, why).await?;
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
        let (first, recorded) = self.read_head(link, budget, Source::HeadRead, None).await?;
        // A watched link's history is read too: a late completion may sit
        // behind a newer head (L3).
        if self.has_sessions(&link.id).await? {
            self.traverse(link, budget, None).await?;
        }
        if self.match_digests(claim, None).await? {
            return Ok(Pulled::Finished);
        }
        match self.order_of(link, &first, recorded.seq).await? {
            Order::Stale => return Ok(Pulled::Again("Drive shows an older state")),
            Order::Contradiction => return Ok(Pulled::Again("one version with two heads")),
            Order::Current => {}
        }
        let pair = &link.pair;
        if first.revision == pair.drive_revision
            && first.md5 == pair.content.md5
            && first.size == pair.content.size
        {
            return Ok(Pulled::Finished);
        }
        if self.regressed(link, &first.revision).await? {
            let why = "the Drive head went back to an older revision";
            self.stop(link, claim.generation, why).await?;
            return Ok(Pulled::Finished);
        }
        if first.size > self.files.max_bytes() as u64 {
            let why = "the Drive content was refused: file is too large";
            self.stop(link, claim.generation, why).await?;
            return Ok(Pulled::Finished);
        }
        let Some(remote) = self.stable_bytes(claim, first).await? else {
            return Ok(Pulled::Again("the Drive file kept changing"));
        };
        self.apply(claim, remote).await
    }

    async fn has_sessions(&self, link: &str) -> Result<bool, Error> {
        Ok(
            sqlx::query_scalar("SELECT EXISTS (SELECT FROM drive_sessions WHERE link_id=$1)")
                .bind(link)
                .fetch_one(&self.pool)
                .await?,
        )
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
                && revision != link.pair.drive_revision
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
            let bound = self.bound_now(&link.id, first.version).await?;
            return Ok(Some(Remote {
                head: first,
                bytes,
                content,
                bound,
            }));
        }
        let cutoff = self.bound_now(&link.id, 0).await?;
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
        let bound = Bound {
            version: second.version,
            ..cutoff
        };
        Ok(Some(Remote {
            head: second,
            bytes,
            content,
            bound,
        }))
    }

    /// What the ledger has committed so far, to be taken before the head read
    /// whose answer it bounds (R12).
    async fn bound_now(&self, link: &str, version: i64) -> Result<Bound, Error> {
        let mut db = self.pool.acquire().await?;
        let seq = store::last_seq(&mut db, link).await?;
        Ok(Bound { seq, version })
    }

    /// The Aulora head's content, as classification compares it.
    async fn local(&self, holder: &Holder, link: &Link) -> Result<(i64, Content), Error> {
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
        let (local_head, local) = self.local(&holder, link).await?;
        let drive = &remote.head.revision;
        let action = pull::classify(&link.pair, local_head, &local, drive, &remote.content);
        match action {
            Action::Unchanged => {}
            Action::Contradiction => {
                let why = "G7: a revision ID returned other bytes";
                self.stop(link, claim.generation, why).await?;
            }
            Action::SameAsPair => {
                self.converge(claim, &remote, link.pair.revision).await?;
            }
            Action::Converged => self.converge(claim, &remote, local_head).await?,
            Action::Import | Action::Diverged => {
                return self.import(claim, &holder, &remote).await;
            }
        }
        Ok(Pulled::Finished)
    }

    /// Both sides hold these bytes already: only the pair moves.
    async fn converge(&self, claim: &Claim, remote: &Remote, aulora: i64) -> Result<(), Error> {
        let link = &claim.link;
        let mut db = self.begin().await?;
        aulora_files::release_in(&mut db, &link.file, Hold::CommonBase, &link.id).await?;
        aulora_files::hold_in(&mut db, &link.file, aulora, Hold::CommonBase, &link.id).await?;
        store::lock_link(&mut db, &link.id, claim.generation).await?;
        let drive = &remote.head.revision;
        store::set_imported(&mut db, &link.id, &link.drive_file, drive, aulora, None).await?;
        let pair = Pair {
            revision: aulora,
            drive_revision: drive.clone(),
            content: remote.content.clone(),
        };
        store::set_pair(&mut db, &link.id, &pair, remote.bound).await?;
        self.commit(db, "move the pair").await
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
        };
        self.probe("import").await;
        let done = self
            .files
            .import(holder, command, &remote.bytes, &attach)
            .await;
        self.probe("imported").await;
        match done {
            Ok(_) => Ok(Pulled::Finished),
            Err(aulora_files::Error::Moved) => Ok(Pulled::Again("the pair moved")),
            Err(aulora_files::Error::Invalid(why)) => {
                let why = format!("the Drive content was refused: {why}");
                self.stop(link, claim.generation, &why).await?;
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
