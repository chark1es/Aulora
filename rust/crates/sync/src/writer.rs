//! Reserve the completion slot before accepting a write. Publish the result
//! under the journal lock, so an echo or ack cannot overtake a queued row.
use crate::{Outbox, Row, Update, journal::Storage};
use std::sync::mpsc::{SyncSender, sync_channel};
use tokio::sync::mpsc::OwnedPermit;

pub struct Request {
    pub row: Row,
    pub replace: Option<String>,
    pub completion: OwnedPermit<Update>,
}

pub fn start(outbox: Outbox) -> SyncSender<Request> {
    let (tx, rx) = sync_channel::<Request>(32);
    std::thread::spawn(move || {
        for Request {
            row,
            replace,
            completion,
        } in rx
        {
            let mut journal = outbox.lock().unwrap();
            let result = journal.enqueue(row.id.clone(), row.body.clone(), replace.as_deref());
            completion.send(match result {
                Ok(Storage::Synced) => Update::Saved(row, replace),
                Ok(Storage::Uncertain) => Update::SaveUncertain(row, replace),
                Err(_) => Update::SaveFailed,
            });
        }
    });
    tx
}
