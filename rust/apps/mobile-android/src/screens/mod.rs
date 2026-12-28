//! One file for each screen. A screen draws part of the model and says what its
//! controls do. To add one, write its file, then name it in [`show`] and in
//! [`Route`].

mod audio;
mod conversation;
mod directory;
mod rows;

use std::rc::Rc;

use aulora_ui_android::{Host, Screen};
use jni::{Env, errors::Result};

use crate::{model::Route, state::State};

/// Under every title, and what TalkBack reads for it.
const OFFLINE: Option<(&str, &str)> =
    Some(("Offline", "Offline preview. Messages stay on this device."));

/// Replaces what the activity shows with whatever the model says is open.
pub fn show(env: &mut Env, host: &Host, state: &Rc<State>) -> Result<()> {
    let route = state.model.borrow().route();
    let state = state.clone();
    host.show(env, |env, number| {
        let screen: Rc<dyn Screen> = match route {
            Route::Directory => Rc::new(directory::Directory::new(env, host, state, number)?),
            Route::Conversation => {
                Rc::new(conversation::Conversation::new(env, host, state, number)?)
            }
            Route::Audio => Rc::new(audio::Audio::new(env, host, state, number)?),
        };
        Ok(screen)
    })
}
