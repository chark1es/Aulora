//! Reserve the completion slot before accepting a write. Publish the result
//! under the journal lock, so an echo or ack cannot overtake a queued row.
use crate::{Outbox, Row, Update, journal::Storage};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::time::Duration;
use tokio::sync::mpsc::OwnedPermit;

pub struct Request {
    pub row: Row,
    pub replace: Option<String>,
    pub notice: OwnedPermit<Update>,
    pub completion: OwnedPermit<Update>,
}

pub fn start(outbox: Outbox) -> SyncSender<Request> {
    let (tx, rx) = sync_channel::<Request>(32);
    std::thread::spawn(move || {
        for request in rx {
            persist(&outbox, request);
        }
    });
    tx
}

fn persist(outbox: &Outbox, request: Request) {
    let Request {
        row,
        replace,
        notice,
        completion,
    } = request;
    let mut journal = outbox.lock().unwrap();
    match journal.enqueue(row.id.clone(), row.body.clone(), replace.as_deref()) {
        Ok(Storage::Synced) => (),
        Err(_) => {
            completion.send(Update::SaveFailed);
            return;
        }
        Ok(Storage::Uncertain) => {
            let updates = notice.send(Update::SaveUncertain);
            let mut delay = Duration::from_millis(100);
            loop {
                drop(journal);
                std::thread::sleep(delay);
                if updates.is_closed() {
                    return;
                }
                journal = outbox.lock().unwrap();
                match journal.confirm_save() {
                    Ok(true) => break,
                    Ok(false) => return, // Revocation superseded the pending save.
                    Err(_) => delay = (delay * 2).min(Duration::from_secs(5)),
                }
            }
        }
    }
    completion.send(Update::Saved(row, replace));
}
