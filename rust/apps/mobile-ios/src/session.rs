//! Keeps the preview's local activity across cold launches.
use std::cell::Cell;

use aulora_chat::SessionFile;
use objc2_foundation::{
    NSSearchPathDirectory, NSSearchPathDomainMask, NSSearchPathForDirectoriesInDomains,
};

use crate::app::with_chat;

thread_local! {
    /// Set once memory and the file no longer need reconciling: the file was
    /// read, or memory replaced it.
    static SETTLED: Cell<bool> = const { Cell::new(false) };
}

/// Library/Caches is private to the app and never backed up. iOS may empty it
/// while the app is closed, which is fine for a preview. The container can move
/// between installs, so the path is looked up each time.
fn file() -> Option<SessionFile> {
    let directories = NSSearchPathForDirectoriesInDomains(
        NSSearchPathDirectory::CachesDirectory,
        NSSearchPathDomainMask::UserDomainMask,
        true,
    );
    let caches = directories.firstObject()?.to_string();
    Some(SessionFile::new(
        std::path::Path::new(&caches).join("offline-preview-session"),
    ))
}

/// Reads the saved session before the first window is built. Later scenes keep
/// what's in memory. After a failed read, the next scene tries again, unless
/// there is newer activity in memory by then.
pub fn restore() {
    if SETTLED.get() || with_chat(|chat| chat.has_activity()) {
        return;
    }
    let Some(file) = file() else { return };
    match file.load() {
        Ok(saved) => {
            if let Some(saved) = saved {
                with_chat(|chat| *chat = saved);
            }
            SETTLED.set(true);
        }
        Err(error) => eprintln!("Couldn't restore the preview session: {error}"),
    }
}

/// Saves the session. A failure leaves memory alone, and the next visit to the
/// background tries again.
pub fn save() {
    // Don't replace a file that couldn't be read with an empty session.
    if !SETTLED.get() && !with_chat(|chat| chat.has_activity()) {
        return;
    }
    let Some(file) = file() else { return };
    match with_chat(|chat| file.save(chat)) {
        Ok(()) => SETTLED.set(true),
        Err(error) => eprintln!("Couldn't save the preview session: {error}"),
    }
}
