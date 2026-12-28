//! Pulling while the sides differ, and pulling a conflicted copy: the edit goes on
//! a branch beside the head, and the pair stays where it is.

use super::{
    Engine,
    pull::{Imported, Pulled, Remote},
    worker::Claim,
};
use crate::{
    Drive, Error,
    store::{self, LinkState},
};
use aulora_files::{Capture, Holder, Import, ObjectStore};
use sha2::{Digest, Sha256};

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// Drive's side moved while the sides differ, or somebody edited a copy. The
    /// edit goes on Drive's branch, and a person decides.
    pub(super) async fn apply_beside(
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
}
