//! The seam for the editors that change a file on the server (PR #194).
//!
//! An editor takes the bytes of a version and a list of edits in words of its own, and
//! gives the bytes of the next version. It does no I/O. The server loads and saves,
//! checks access, and calls it on a thread where it may take its time.
use crate::State;
use aulora_api::files::Format;
use serde_json::Value;
use std::sync::Arc;

/// Why something can't be done, in words that can be shown. Nothing from the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // An editor makes them.
pub(crate) struct Refusal(pub &'static str);

/// **The same input gives the same output**, byte for byte: a client that lost the
/// answer sends its edits again, and a save is recognized by its content.
pub(crate) trait Editor: Send + Sync + 'static {
    fn edits(&self, format: Format) -> bool;
    /// What a client needs to show the file and to say what it wants changed.
    fn outline(&self, format: Format, bytes: &[u8]) -> Result<Value, Refusal>;
    fn apply(&self, format: Format, bytes: &[u8], edits: &Value) -> Result<Vec<u8>, Refusal>;
}

/// Connects the editors, once, before the first request.
#[allow(dead_code)] // With the document engines.
pub(crate) fn use_editors(state: &State, editors: Vec<Arc<dyn Editor>>) {
    let _ = state.files().editors.set(editors);
}

pub(super) fn editor(state: &State, format: Format) -> Option<Arc<dyn Editor>> {
    let editors = state.files().editors.get()?;
    editors.iter().find(|editor| editor.edits(format)).cloned()
}
