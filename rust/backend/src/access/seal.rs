//! Names and topics of channels are content, so they are sealed as in 1.x,
//! under the same two scopes and without a record ID.
use crate::{Result, State};
use aulora_crypto::{Context, scope};

pub(super) const NAME: &str = scope::CHANNEL_NAME;
pub(super) const TOPIC: &str = scope::CHANNEL_TOPIC;

pub(super) fn seal(state: &State, scope: &'static str, text: &str) -> Result<String> {
    let sealed = state.keys().seal_string(&Context::new(scope), text);
    Ok(sealed.map_err(anyhow::Error::from)?)
}

/// `None` if it can't be opened. One damaged name, or one under a lost key,
/// must not keep everybody out of the whole workspace.
pub(super) fn open(state: &State, scope: &'static str, sealed: &str) -> Option<String> {
    match state.keys().open_string(&Context::new(scope), sealed) {
        Ok(text) => Some(text),
        Err(e) => {
            eprintln!("a stored {scope} can't be opened: {e}");
            None
        }
    }
}
