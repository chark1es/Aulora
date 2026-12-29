//! What the app knows and what each action does to it, without any Android
//! types. Screens read these and draw them, so all of it runs in host tests.
//!
//! A new feature adds a file here, a field on [`Model`], a [`Route`], and a file
//! in `screens`.

pub mod archive;
pub mod chat;
pub mod edit;
pub mod length;
pub mod picks;
pub mod saved;
pub mod search;
pub mod tone;
pub mod voice;

use chat::ChatModel;

/// Everything that a rotation hands to the next activity.
#[derive(Default)]
pub struct Model {
    pub chat: ChatModel,
    /// The audio screen covers whatever was open before it.
    pub audio: bool,
}

/// The screen to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Directory,
    Conversation,
    Audio,
}

impl Model {
    pub fn route(&self) -> Route {
        if self.audio {
            Route::Audio
        } else if self.chat.title().is_some() {
            Route::Conversation
        } else {
            Route::Directory
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_audio_screen_returns_to_what_was_open() {
        let mut model = Model::default();
        assert_eq!(model.route(), Route::Directory);
        assert!(model.chat.open(0));
        assert_eq!(model.route(), Route::Conversation);
        model.audio = true;
        assert_eq!(model.route(), Route::Audio);
        model.audio = false;
        assert_eq!(model.route(), Route::Conversation);
    }
}
