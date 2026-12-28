//! The pictures of a call: which there are, and in which size the stage shows them.
//! The engine asks LiveKit only for those, and in that size.
use super::Desk;
use aulora_client_calls::{Line as Number, Session};
use aulora_web_call::Source;
use leptos::prelude::*;
use std::collections::BTreeMap;
use web_sys::MediaStream;

/// The identity of its owner, and whether it is a screen. One's own have no
/// identity.
pub type Picture = (String, bool);
/// Each with the line that it came over.
pub type Pictures = BTreeMap<Picture, (Number, MediaStream)>;
/// In pixels. Nothing of it is seen if both are 0.
pub type Size = (u32, u32);

fn source((_, is_share): &Picture) -> Source {
    if *is_share {
        Source::Share
    } else {
        Source::Camera
    }
}

impl Desk {
    /// A line has a picture, or has it no more.
    pub(super) fn picture_came(
        self,
        number: Number,
        picture: Picture,
        stream: Option<&MediaStream>,
    ) {
        self.pictures.update(|all| {
            if let Some(stream) = stream {
                // `stream.clone()` would be the browser's own, with new tracks.
                all.insert(picture, (number, Clone::clone(stream)));
            } else if all.get(&picture).is_some_and(|(from, _)| *from == number) {
                // Another line may have it already.
                all.remove(&picture);
            }
        });
    }

    /// Everything that came over a line goes with it.
    pub(super) fn drop_pictures(self, number: Number) {
        self.pictures
            .update(|all| all.retain(|_, (from, _)| *from != number));
    }

    pub fn stream(self, picture: &Picture) -> Option<MediaStream> {
        self.pictures
            .with(|all| all.get(picture).map(|(_, stream)| Clone::clone(stream)))
    }

    /// Asks for a picture in the size that it has on the screen.
    pub fn show(self, picture: &Picture, size: Size) {
        let known = self
            .shown
            .with_value(|shown| shown.get(picture) == Some(&size));
        if known {
            return;
        }
        self.shown.update_value(|shown| {
            shown.insert(picture.clone(), size);
        });
        self.each(|line| line.show(picture.0.clone(), source(picture), size.0, size.1));
    }

    /// It has no place on the screen any more. The sound of a share goes on.
    pub fn hide(self, picture: &Picture) {
        if picture.1 && self.sharer.with_value(|sharer| *sharer == picture.0) {
            self.show(picture, (0, 0));
            return;
        }
        let was = self
            .shown
            .try_update_value(|shown| shown.remove(picture))
            .flatten();
        if was.is_some() {
            self.each(|line| line.hide(picture.0.clone(), source(picture)));
        }
    }

    /// Whoever shares is heard everywhere in the app, also without the stage.
    pub(super) fn fit_share(self) {
        let sharer = self.session.with_value(|session| {
            let session = session.as_ref()?;
            let call = session.call()?;
            let user = call.sharer.as_ref().filter(|user| *user != session.me())?;
            let row = call.participants.iter().find(|row| row.user == *user)?;
            Some(row.identity.clone())
        });
        let sharer = sharer.unwrap_or_default();
        let old = self.sharer.get_value();
        if old == sharer {
            return;
        }
        self.sharer.set_value(sharer.clone());
        if !old.is_empty() {
            self.hide(&(old, true));
        }
        if !sharer.is_empty() {
            self.show(&(sharer, true), (0, 0));
        }
    }

    /// A new line knows nothing of what is on the screen.
    pub(super) fn show_again(self, number: Number) {
        self.with_line(number, |connection| {
            self.shown.with_value(|shown| {
                for (picture, (width, height)) in shown {
                    let (who, source) = (picture.0.clone(), source(picture));
                    connection.line.show(who, source, *width, *height);
                }
            });
        });
    }

    /// Whether this person is in the call.
    pub fn is_inside(self, call: &aulora_api::Id) -> bool {
        self.read(|session| session.call().is_some_and(|own| own.id == *call)) == Some(true)
    }

    pub fn is_me(self, identity: &str) -> bool {
        let found = self.read(|session: &Session| {
            let rows = session.call().map(|call| &call.participants);
            let row = rows?.iter().find(|row| row.identity == identity)?;
            Some(row.user == *session.me())
        });
        found.flatten() == Some(true)
    }
}
