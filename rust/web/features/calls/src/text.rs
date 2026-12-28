//! What is said about calls.
use crate::desk::{Desk, Trouble};
use aulora_api::{
    Id,
    calls::{Call, Participant},
};
use aulora_client_calls::{Notice, Off, stopped};
use leptos::prelude::With;

/// `Ana`, `Ana and Ben`, or `Ana, Ben and 2 others`.
pub fn list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [one, two] => format!("{one} and {two}"),
        [one, two, three] => format!("{one}, {two} and {three}"),
        [one, two, rest @ ..] => format!("{one}, {two} and {} others", rest.len()),
    }
}

/// The name of somebody in a call. A guest's is what they typed.
pub fn name(desk: Desk, user: &Id, guest: Option<&String>) -> String {
    match guest {
        Some(typed) => format!("{typed} (guest)"),
        None => (desk.facts.person)(user),
    }
}

/// What there is to say about somebody, in words.
pub fn state(desk: Desk, row: &Participant) -> String {
    let mut words = vec![];
    if row.silenced {
        words.push("Muted by a moderator");
    } else if row.media.deafened {
        words.push("Deafened");
    } else if row.media.muted {
        words.push("Muted");
    } else if desk.voices.with(|all| all.contains_key(&row.identity)) {
        words.push("Speaking");
    }
    if desk.weak.with(|all| all.contains_key(&row.identity)) {
        words.push("Poor connection");
    }
    words.join(", ")
}

/// Where a call is.
pub fn title(desk: Desk, call: &Call) -> String {
    let place = call.channel.as_ref().and_then(desk.facts.channel);
    place.map_or_else(|| "Meeting".to_owned(), |place| place.title)
}

/// How long something lasts, as `1:02:03` or `2:03`.
pub fn duration(milliseconds: i64) -> String {
    let seconds = (milliseconds / 1000).max(0);
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes}:{seconds:02}")
    }
}

pub fn notice(desk: Desk, notice: &Notice) -> String {
    let who = |ask: &[Id]| {
        let names: Vec<String> = ask.iter().map(|id| (desk.facts.person)(id)).collect();
        if names.is_empty() {
            "A moderator can let you in again.".to_owned()
        } else {
            format!("{} can let you in again.", list(&names))
        }
    };
    match notice {
        Notice::Full => "This call is full.".into(),
        Notice::Ended => "The call has ended.".into(),
        Notice::Off => desk
            .off()
            .map_or("There are no calls here right now.", Off::sentence)
            .into(),
        Notice::Stopped => stopped(desk.off()).into(),
        Notice::Alone { after_seconds } => {
            let minutes = after_seconds.map_or(0, |seconds| seconds / 60);
            match minutes {
                0 => "The call has ended, because you were alone in it.".into(),
                1 => "The call has ended, because you were alone in it for a minute.".into(),
                _ => format!(
                    "The call has ended, because you were alone in it for {minutes} minutes."
                ),
            }
        }
        Notice::Lost => "The connection to the call was lost.".into(),
        Notice::TakenOver => "You're in the call on another device now.".into(),
        Notice::Removed { ask } => format!("You were removed from the call. {}", who(ask)),
        Notice::Meeting { ask } => format!(
            "A meeting has begun here, and you aren't invited to it. {}",
            who(ask)
        ),
        Notice::Gone => "You aren't in the call any more.".into(),
        Notice::NotOpen { .. } => "This call isn't open yet. You can wait on its page.".into(),
        Notice::MustAsk => "A host has to let you in. You can ask on the page of the call.".into(),
        Notice::Occupied => {
            "Another planned call is using this channel right now. Try again when it's over.".into()
        }
    }
}

/// What is wrong, and the name of the button that helps.
pub fn trouble(trouble: Trouble) -> (&'static str, &'static str) {
    match trouble {
        Trouble::Refused => (
            "Nobody hears you, because this browser doesn't let Aulora use the microphone. Allow it in this site's settings, beside the address, and try again.",
            "Try again",
        ),
        Trouble::Missing => (
            "Nobody hears you, because no microphone was found. Connect one and try again.",
            "Try again",
        ),
        Trouble::Busy => (
            "Nobody hears you, because the microphone can't be used. Another program may have it.",
            "Try again",
        ),
        Trouble::Lost => (
            "Nobody hears you, because the microphone was disconnected.",
            "Use another one",
        ),
        Trouble::Unknown => (
            "Nobody hears you, because the microphone didn't start.",
            "Try again",
        ),
        Trouble::Blocked => (
            "This browser doesn't play any sound before you allow it.",
            "Play the call",
        ),
        Trouble::Silent => (
            "You hear nothing, because this browser doesn't start the sound. Check that speakers or headphones are connected, and try again.",
            "Try again",
        ),
        // Only pictures have these.
        Trouble::Still | Trouble::ShareRefused | Trouble::ShareFailed | Trouble::ShareEnded => {
            picture(trouble)
        }
    }
}

/// The same for the camera and the shared screen.
pub fn picture(trouble: Trouble) -> (&'static str, &'static str) {
    match trouble {
        Trouble::Refused => (
            "Nobody sees you, because this browser doesn't let Aulora use the camera. Allow it in this site's settings, beside the address, and try again.",
            "Try again",
        ),
        Trouble::Missing => (
            "Nobody sees you, because no camera was found. Connect one and try again.",
            "Try again",
        ),
        Trouble::Busy => (
            "Nobody sees you, because the camera can't be used. Another program may have it.",
            "Try again",
        ),
        Trouble::Lost => (
            "Nobody sees you, because the camera was disconnected.",
            "Use another one",
        ),
        Trouble::Still => (
            "Your camera sends no picture. Choose another one or turn it off and on.",
            "Turn it off and on",
        ),
        Trouble::ShareRefused => (
            "Your screen isn't shared, because the computer doesn't let this browser record it. Allow it in the computer's settings and try again.",
            "Try again",
        ),
        Trouble::ShareFailed => (
            "Your screen isn't shared, because this browser couldn't start it.",
            "Try again",
        ),
        Trouble::ShareEnded => (
            "Your screen isn't shared any more, because the call had to connect again.",
            "Share again",
        ),
        Trouble::Unknown | Trouble::Blocked | Trouble::Silent => (
            "Nobody sees you, because the camera didn't start.",
            "Try again",
        ),
    }
}
