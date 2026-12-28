//! A file that somebody has picked, before or without a link.

use super::{Engine, call::point};
use crate::{
    Call, Drive, Error, Metadata, Pins,
    rules::{EARLY_PURGE, PIN_HEADROOM, REQUEST_MS},
};
use aulora_files::ObjectStore;
use std::collections::BTreeMap;

/// So many pages of a history are read before a link. What lies behind them isn't counted.
const PAGES: usize = 5;

impl<D: Drive, S: ObjectStore> Engine<D, S> {
    /// What Drive says of a file. `reference` is a grant as the host keeps it, and the
    /// host has made sure whose it is.
    pub async fn look(&self, reference: &str, drive_file: &str) -> Result<Metadata, Error> {
        let call = plain(reference);
        let request = self.drive.metadata(&call, drive_file, true);
        Ok(self.once(point!("metadata"), request).await?)
    }

    /// What Drive's history of a file holds, for whoever is about to link it. At least so
    /// much: a listing can leave versions out. Writes nothing and pins nothing.
    pub async fn depth(&self, reference: &str, drive_file: &str) -> Result<Pins, Error> {
        let mut call = plain(reference);
        call.shared_drive = self.look(reference, drive_file).await?.drive_id;
        let (mut found, mut next) = (BTreeMap::new(), None::<String>);
        for _ in 0..PAGES {
            let request = self
                .drive
                .list_revisions(&call, drive_file, next.as_deref());
            let page = self.once(point!("list revisions"), request).await?;
            let all = page.revisions.into_iter();
            found.extend(all.map(|one| (one.id, one.keep_forever)));
            next = page.next;
            if next.is_none() {
                break;
            }
        }
        let pinned = found.values().filter(|pinned| **pinned).count();
        let unpinned = found.len() - pinned;
        Ok(Pins {
            listed: found.len(),
            pinned,
            headroom: PIN_HEADROOM.saturating_sub(pinned),
            unpinned,
            early_purge: unpinned >= EARLY_PURGE,
            kept: Vec::new(),
        })
    }

    /// The file as it is now, for a copy that has nothing to do with Drive afterwards.
    /// The bytes are those of one revision: they match its checksum, and it was the
    /// head before and after. Writes nothing and pins nothing.
    pub async fn fetch(
        &self,
        reference: &str,
        drive_file: &str,
    ) -> Result<(Metadata, Vec<u8>), Error> {
        let meta = self.look(reference, drive_file).await?;
        if meta.google_native || meta.trashed {
            return Err(Error::Invalid("this Drive file cannot be copied"));
        }
        let mut call = plain(reference);
        call.shared_drive = meta.drive_id.clone();
        let shared = meta.drive_id.is_some();
        for _ in 0..3 {
            let request = self.drive.head(&call, drive_file, shared);
            let before = self.once(point!("head"), request).await?;
            let size = before.size;
            let max = usize::try_from(size).unwrap_or(usize::MAX);
            if max > self.files.max_bytes() {
                return Err(Error::Invalid("file is too large"));
            }
            let download = Call {
                timeout_ms: crate::rules::send_timeout(size),
                ..call.clone()
            };
            let request = self.drive.download(&download, drive_file, shared, max);
            let bytes = self.once(point!("download"), request).await?;
            let request = self.drive.head(&call, drive_file, shared);
            let after = self.once(point!("head"), request).await?;
            let same = after.revision == before.revision && after.md5 == before.md5;
            if same && self.drive.of(&bytes) == after.md5 && bytes.len() as u64 == after.size {
                return Ok((meta, bytes));
            }
        }
        Err(Error::Invalid("the Drive file kept changing"))
    }
}

fn plain(reference: &str) -> Call {
    Call {
        grant: reference.to_owned(),
        timeout_ms: REQUEST_MS,
        shared_drive: None,
    }
}
