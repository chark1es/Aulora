//! The seam for the editors that read and change a file on the server.
//!
//! An editor takes the bytes of a version, and gives what they hold or the bytes of the
//! next version. It does no I/O of the server's. The server loads and saves, checks
//! access, and calls it on a thread where it may take its time.
use super::engines::Engines;
use crate::State;
use aulora_api::{
    documents::{Edits, TextKind},
    files::Format,
};
use std::{borrow::Cow, sync::Arc};

/// Why nothing came of it, in words that can be shown. Nothing from the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// It can't be done.
    No(Cow<'static, str>),
    /// The edits don't fit the version that is there now.
    Moved(Cow<'static, str>),
    /// Others are first. It can be asked again in a moment.
    Busy,
}

/// Who makes an edit, and when. Marks in a PDF say so.
#[derive(Clone, Debug)]
pub(crate) struct Author {
    pub name: String,
    pub at: i64,
}

pub(crate) struct Change {
    pub format: Format,
    pub kind: TextKind,
    /// The version that the edits count places in.
    pub base: Vec<u8>,
    /// The current one, if it is another. The edits go into this one if they still fit.
    pub head: Option<Vec<u8>>,
    /// The other version of a conflict, if the edits take over what it has. Then there is no
    /// `head`.
    pub other: Option<Vec<u8>>,
    pub edits: Edits,
    pub by: Author,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Changed {
    pub bytes: Vec<u8>,
    pub stale_charts: bool,
}

pub(crate) trait Editor: Send + Sync + 'static {
    fn edits(&self, format: Format) -> bool;
    /// What the file holds, in parts. Each is the JSON of a `documents::Content`.
    fn view(&self, format: Format, kind: TextKind, bytes: &[u8]) -> Result<Vec<Vec<u8>>, Refusal>;
    fn apply(&self, change: &Change) -> Result<Changed, Refusal>;
    /// The bytes of one picture in the file, by the name that a view gives. It can be decoded.
    fn image(&self, _format: Format, _part: &str, _bytes: &[u8]) -> Result<Vec<u8>, Refusal> {
        Err(Refusal::No(
            "files of this kind have no pictures here".into(),
        ))
    }
    /// A PDF whose marks are a part of its pages.
    fn drawn(&self, _bytes: &[u8]) -> Result<Vec<u8>, Refusal> {
        Err(Refusal::No("this server can't draw into pages".into()))
    }
}

/// Takes these editors instead of the server's own. Once, before the first request.
#[cfg(test)]
pub(crate) fn use_editors(state: &State, editors: Vec<Arc<dyn Editor>>) {
    let _ = state.files().editors.set(editors);
}

pub(super) fn editor(state: &State, format: Format) -> Option<Arc<dyn Editor>> {
    let own = || -> Vec<Arc<dyn Editor>> {
        let places = state.files().places(state.env());
        vec![Arc::new(Engines::of(state.env(), places))]
    };
    let editors = state.files().editors.get_or_init(own);
    editors.iter().find(|editor| editor.edits(format)).cloned()
}
