//! What somebody did with files that the server doesn't have. Signing out and deleting the account
//! take it from this device, so they ask before.

use std::{
    collections::BTreeSet,
    hash::{DefaultHasher, Hash, Hasher},
};

use aulora_client_files::session::{Draft, Session};
use aulora_storage::{Error, Result, Store};
use serde::de::DeserializeOwned;

use crate::{
    docs,
    drive::{Drive, Found, SLOT, Waiting},
    file::EDITS_SLOT,
    keeper::{Slot, WORK, whole},
    keeps,
    words::typed,
};

/// Where this crate keeps something of its own among the drafts. Nobody has written that.
pub const OWN_SLOTS: [&str; 1] = [SLOT];

const UNREADABLE: Error = Error::Damaged("what isn’t saved of the files");

/// Whether this device has changes to files, or files on their way to the server, that the server
/// doesn't have. Also if nobody has looked at any since the start. A download isn't one, and
/// neither is an upload that has failed: the person was told, and the file is still where it was.
/// Can wait for the disk.
///
/// # Errors
///
/// The store can't be read, or a part of it is damaged and nothing else was found. Then there can
/// be some.
pub fn has_unsaved(store: &Store) -> Result<bool> {
    let work = store.drafts(WORK)?;
    let mut damaged = work.damaged;
    for text in &work.texts {
        match serde_json::from_str::<Found>(text) {
            Ok(Found::Up { upload, save }) if save.is_none() && upload.has_failed() => {}
            Ok(Found::Down(_)) => {}
            Ok(Found::Up { .. } | Found::Save(_)) => return Ok(true),
            Err(_) => damaged = true,
        }
    }
    // Each file and document has its own draft, and this says which of them have one.
    let own = Slot::new(format!("user:{}", store.account().id()), SLOT);
    let waiting = kept::<Waiting>(store, &own).unwrap_or_else(|_| {
        damaged = true;
        None
    });
    let waiting = waiting.unwrap_or_default();
    let files = waiting.edited.iter().map(keeps::stream);
    for stream in files.chain(waiting.docs.iter().map(docs::stream)) {
        match kept::<Draft>(store, &Slot::new(stream, EDITS_SLOT)) {
            Ok(Some(draft)) => {
                if Session::restore(draft).draft().is_some() {
                    return Ok(true);
                }
            }
            // Access to it has ended, and it is being erased.
            Ok(None) | Err(Error::Denied) => {}
            Err(_) => damaged = true,
        }
    }
    if damaged { Err(UNREADABLE) } else { Ok(false) }
}

/// Nothing if nothing is kept there.
fn kept<T: DeserializeOwned>(store: &Store, slot: &Slot) -> Result<Option<T>> {
    let text = whole(store, slot)?;
    if text.is_empty() {
        return Ok(None);
    }
    serde_json::from_str(&text)
        .map_err(|_| UNREADABLE)
        .map(Some)
}

impl Drive {
    /// Stands for what only the memory has: the device hasn't written it down, or its place is gone
    /// and nobody has [taken](Self::take_rescued) it. Ask after [`rest`](Self::rest), once the
    /// device has answered.
    pub fn unwritten_mark(&self) -> Option<u64> {
        let behind = self.hub.behind().filter(|(slot, _)| slot.name != SLOT);
        let behind: Vec<_> = behind
            .map(|(slot, version)| (slot.stream.clone(), slot.name.to_string(), version))
            .collect();
        let rescued: Vec<&str> = self
            .hub
            .rescued
            .iter()
            .map(|own| own.text.as_str())
            .collect();
        if behind.is_empty() && rescued.is_empty() {
            return None;
        }
        let mut mark = DefaultHasher::new();
        (behind, rescued).hash(&mut mark);
        Some(mark.finish())
    }

    /// The words in it, for copying. A change without any, such as a new width of a column, isn't in
    /// here.
    pub fn unwritten_words(&self) -> Vec<String> {
        let behind = self
            .hub
            .behind()
            .filter(|(slot, _)| slot.name == EDITS_SLOT);
        let behind: BTreeSet<&str> = behind.map(|(slot, _)| slot.stream.as_str()).collect();
        let sheets = self.sheets.edited().into_iter();
        let sheets = sheets.filter(|id| behind.contains(keeps::stream(id).as_str()));
        let sheets = sheets.filter_map(|id| self.sheets.get(&id)?.unsaved());
        let docs = self.docs.edited().into_iter();
        let docs = docs.filter(|id| behind.contains(docs::stream(id).as_str()));
        let docs = docs.filter_map(|id| self.docs.get(&id)?.unsaved());
        let words = sheets.chain(docs).map(|edits| typed(&edits));
        let rescued = self.hub.rescued.iter().map(|own| own.text.clone());
        let words = words.chain(rescued);
        words.filter(|text| !text.trim().is_empty()).collect()
    }

    /// Stands for the same things, of what is known here. Another number after each change, and
    /// nothing if there is none. What a restart left is in it once [`is_ready`](Self::is_ready):
    /// before that, only [`has_unsaved`] knows.
    pub fn unsaved_mark(&self) -> Option<u64> {
        let drafts = self
            .sheets
            .edited()
            .into_iter()
            .map(|id| keeps::stream(&id));
        let docs = self.docs.edited().into_iter().map(|id| docs::stream(&id));
        let drafts = drafts.chain(docs).map(|stream| {
            let version = self.hub.version(&Slot::new(stream.clone(), EDITS_SLOT));
            (stream, version)
        });
        let drafts: Vec<(String, u64)> = drafts.collect();
        let uploads: Vec<u64> = self.uploads.unfinished().collect();
        let saves: Vec<u64> = self.saves.all.iter().map(|save| save.number).collect();
        if drafts.is_empty() && uploads.is_empty() && saves.is_empty() {
            return None;
        }
        let mut mark = DefaultHasher::new();
        (drafts, uploads, saves).hash(&mut mark);
        Some(mark.finish())
    }
}
