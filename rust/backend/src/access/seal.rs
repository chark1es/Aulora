//! Names and topics of channels are content, so they are sealed as in 1.x,
//! under the same two scopes and without a record ID.
use crate::{Result, State};

pub(super) const NAME: &str = "channel.name";
pub(super) const TOPIC: &str = "channel.topic";

// TODO(#172): use `State::keys` once the shared base has it. This package can't
// be merged before that.
pub(super) fn seal(_state: &State, _scope: &'static str, text: &str) -> Result<String> {
    Ok(text.to_owned())
}

pub(super) fn open(_state: &State, _scope: &'static str, sealed: &str) -> Result<String> {
    Ok(sealed.to_owned())
}
