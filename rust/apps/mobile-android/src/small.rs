//! The small window that Android keeps over other apps when someone leaves a call in which others
//! can be seen. It shows one of them, and has buttons to mute and to leave.
//!
//! Android asks nobody: from version 12 on it opens the window by itself, if the app has said so
//! before, and older ones do it when the app wants to. So the app says after every change whether
//! there is something to see. Their own camera goes on in it, because Android and the person still
//! see the call there. It goes off with the window.

use std::cell::Cell;

use aulora_media::engine::TileKey;
use aulora_screens::calling::{Call, Shown};
use jni::{Env, errors::Result, sys::jint};

use crate::{android::*, call, voice::notification};

/// What a window would be like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wish {
    /// Which call its buttons are for: [`Call::turn`].
    turn: u64,
    /// It shows a screen, and not a person.
    is_wide: bool,
    is_muted: bool,
}

/// Nothing if there is nobody to see.
pub fn wish(call: &Call) -> Option<Wish> {
    let shown = one(&call.stage).filter(|_| call.is_on())?;
    Some(Wish {
        turn: call.turn,
        is_wide: shown.is_whole(),
        is_muted: call.is_muted,
    })
}

/// The picture for the small window: what is in front, or else whoever speaks. Never one's own.
pub fn one(stage: &[Shown]) -> Option<&Shown> {
    let others = || {
        let each = stage.iter();
        each.filter(|shown| matches!(shown.picture, Some(TileKey::Remote(_))))
    };
    let front = others().find(|shown| shown.is_front);
    let front = front.or_else(|| others().find(|shown| shown.is_speaking));
    front.or_else(|| others().next())
}

/// What Android has heard for one activity.
#[derive(Default)]
pub struct Told(Cell<Option<Wish>>);

impl Told {
    /// Tells Android what has changed.
    pub fn follow(&self, env: &mut Env, activity: &Activity, new: Option<Wish>) {
        if self.0.replace(new) == new {
            return;
        }
        let told = describe(env, activity, new)
            .and_then(|how| activity.set_picture_in_picture_params(env, &how));
        if told.is_err() {
            // Some phones have no such window. The call goes on without.
            env.exception_clear();
        }
    }

    /// Someone goes to another app. For versions that open no window by themselves.
    pub fn leaves(&self, env: &mut Env, activity: &Activity) {
        let Some(wish) = self.0.get().filter(|_| !since(31)) else {
            return;
        };
        let opened = describe(env, activity, Some(wish))
            .and_then(|how| activity.enter_picture_in_picture_mode(env, &how));
        if opened.is_err() {
            env.exception_clear();
        }
    }
}

fn describe<'local>(
    env: &mut Env<'local>,
    activity: &Activity,
    wish: Option<Wish>,
) -> Result<PictureInPictureParams<'local>> {
    let mut how = PictureInPictureParamsBuilder::new(env)?;
    if since(31) {
        how = how.set_auto_enter_enabled(env, wish.is_some())?;
    }
    let Some(wish) = wish else {
        return how.build(env);
    };
    // The shape in which the call's screen draws each of them.
    let (width, height) = if wish.is_wide { (16, 9) } else { (4, 3) };
    let shape = Rational::new(env, width, height)?;
    let buttons = ArrayList::new(env)?;
    let mute = if wish.is_muted {
        ("ic_muted", "Unmute", call::UNMUTE)
    } else {
        ("ic_audio", "Mute", call::MUTE)
    };
    for (icon, words, action) in [mute, ("ic_leave", "Leave call", call::LEAVE)] {
        let action = call::says(action, wish.turn);
        let button = button(env, activity.as_ref(), (icon, words, &action))?;
        buttons.add(env, &button)?;
    }
    how.set_aspect_ratio(env, &shape)?
        .set_actions(env, &buttons)?
        .build(env)
}

/// It tells the service, like a button of the notification.
fn button<'local>(
    env: &mut Env<'local>,
    context: &Context,
    (icon, words, action): (&str, &str, &str),
) -> Result<RemoteAction<'local>> {
    let icon = notification::drawable(env, context, icon)?;
    let icon = Icon::create_with_resource(env, context, icon)?;
    let words = env.new_string(words)?;
    let does = notification::tells_service(env, context, action)?;
    RemoteAction::new(env, &icon, &words, &words, &does)
}

/// Whether the activity is in such a window now.
pub fn is_in(env: &mut Env, activity: &Activity) -> bool {
    activity
        .is_in_picture_in_picture_mode(env)
        .unwrap_or_else(|_| {
            env.exception_clear();
            false
        })
}

/// The corners of a phone are round, so a window has no room for more lines than this.
pub const LINES: jint = 2;

#[cfg(test)]
mod tests {
    use aulora_client_calls::stage::{Kind, Tile};
    use aulora_media::{
        control::SeatIdentity,
        transport::{Source, TrackKey},
    };

    use super::*;

    fn shown(name: &str, picture: Option<TileKey>) -> Shown {
        Shown {
            tile: Tile {
                identity: name.into(),
                kind: Kind::Person,
            },
            picture,
            name: name.into(),
            is_front: false,
            is_pinned: false,
            is_speaking: false,
        }
    }

    fn other(name: &str) -> Shown {
        let track = TrackKey {
            seat: SeatIdentity(name.into()),
            source: Source::Camera,
        };
        shown(name, Some(TileKey::Remote(track)))
    }

    #[test]
    fn it_shows_what_is_in_front_and_then_whoever_speaks() {
        let name = |stage: &[Shown]| one(stage).map(|shown| shown.name.clone());
        let mut stage = [
            shown("you", Some(TileKey::OwnCamera)),
            shown("noor", None),
            other("theo"),
            other("ana"),
            other("eli"),
        ];
        // Not one's own, and nobody without a picture.
        assert_eq!(name(&stage[..2]), None);
        assert_eq!(name(&stage).as_deref(), Some("theo"));
        (stage[0].is_speaking, stage[3].is_speaking) = (true, true);
        assert_eq!(name(&stage).as_deref(), Some("ana"));
        (stage[1].is_front, stage[4].is_front) = (true, true);
        assert_eq!(name(&stage).as_deref(), Some("eli"));
    }
}
