//! What every app says about a call that the engine runs. In one place, because people
//! compare them.

use aulora_media::{
    audio::device::DeviceError,
    control::{PutOutBecause, Refusal},
    engine::{CallView, Phase, Problem},
    quality::Stage,
    session::{Notice, TranscriptNotice},
    share::ShareError,
    transcriber::{StoppedBecause, TranscriberState},
    transport::Source,
};

use crate::Unsent;

/// The question while the view has `elsewhere`.
pub const ELSEWHERE: &str = "You’re in a call on another device. Move it here?";

/// Stands there as long as the view has a `transcription`, with [`own_voice`] and
/// [`unheard`] below it. Only once all of it is drawn has the notice been shown.
pub const TRANSCRIBED: &str = "This call is being transcribed.";

/// The voice of this person stays out of a transcript in any case, because the device has nothing
/// that could send it to the transcriber.
pub const NEVER_WRITTEN: &str = "What you say on this device isn’t written down.";

/// What the transcript means for this person's own voice.
#[must_use]
pub fn own_voice(view: &CallView) -> Option<&'static str> {
    let stood = view.transcription.as_ref()?.notice == TranscriptNotice::Stood;
    Some(match view.transcriber {
        TranscriberState::KeptOut => "You opted out. What you say isn’t written down.",
        TranscriberState::Off if !stood => {
            "What you say will be written down in a moment. Opt out to keep your voice out of it."
        }
        // Also while it connects: the last seconds wait, and are written down then.
        TranscriberState::Off | TranscriberState::Connecting | TranscriberState::Ready => {
            "What you say is written down while your microphone is on. Mute, or opt out, to stop."
        }
        TranscriberState::Reconnecting => {
            "The connection to the transcriber was lost. Some of what you say may be missing."
        }
        TranscriberState::Stopped(why) => match why {
            StoppedBecause::Elsewhere => "Your voice is written down from another of your devices.",
            StoppedBecause::NoModel => {
                "What you say isn’t written down, because the transcriber has no speech model."
            }
            StoppedBecause::Rejected => {
                "What you say isn’t written down, because the transcriber doesn’t understand this app."
            }
            StoppedBecause::Unreachable => {
                "What you say isn’t written down, because the transcriber doesn’t answer."
            }
            StoppedBecause::Unsupported => NEVER_WRITTEN,
        },
    })
}

/// Why nobody hears this person yet, though they aren't muted.
#[must_use]
pub fn unheard(view: &CallView) -> Option<&'static str> {
    let holds = view.transcription.as_ref()?.holds_sound;
    holds.then_some("The others can’t hear you until you’ve had time to read this.")
}

#[must_use]
pub fn phase(phase: Phase) -> Option<&'static str> {
    match phase {
        Phase::Idle => None,
        Phase::Joining | Phase::Connecting => Some("Joining…"),
        Phase::Connected => Some("You’re in this call."),
        Phase::Resuming | Phase::Restarting => Some("Reconnecting…"),
    }
}

#[must_use]
pub fn refusal(refusal: &Refusal) -> &'static str {
    match refusal {
        Refusal::Elsewhere { .. } | Refusal::SeatTaken => "You joined on another device.",
        Refusal::Forbidden => "You can’t join this call.",
        Refusal::Ended => "This call has ended.",
        Refusal::Full => "This call is full.",
        Refusal::Unavailable => "This server has no calls at the moment.",
        Refusal::NotOpen { .. } => "This meeting isn’t open yet. You can wait on its page.",
        Refusal::MustAsk => "A host has to let you in. You can ask on the page of the meeting.",
        // With how many: see `in_use`.
        Refusal::InUse { .. } => "People who aren’t invited are in this channel’s call.",
        Refusal::Occupied => "Another meeting is using this channel now.",
        Refusal::Unreachable => "The server doesn’t answer. Try again.",
    }
}

#[must_use]
pub fn notice(view: &CallView) -> Option<&'static str> {
    let meeting = view
        .put_out
        .as_ref()
        .is_some_and(|out| out.because == PutOutBecause::Meeting);
    Some(match view.notice? {
        Notice::Alone { .. } => "The call ended because you were alone in it.",
        Notice::Closed => "The call has ended.",
        Notice::Unanswered => "Nobody answered.",
        Notice::Removed if meeting => "A meeting for invited people began in this call.",
        Notice::Removed => "You were removed from the call.",
        Notice::Displaced => "You joined on another device.",
        Notice::Lost => "The connection to the call was lost.",
        Notice::Unavailable => "The server has stopped its calls.",
    })
}

/// While someone is alone in a call that ends because of it. Say it once and not every second,
/// with a way to stay.
pub const ALONE: &str = "You’re alone here, so the call ends soon.";

/// What became of one's own camera because the connection is poor, in the words of the web client.
/// Say it as long as the view says so, with a way to undo it.
#[must_use]
pub fn reduced(view: &CallView) -> Option<&'static str> {
    match view.reduction {
        Stage::Reduced if view.media.camera => Some(
            "Your connection is poor, so your camera sends a smaller picture. That keeps the call clear.",
        ),
        Stage::AudioOnly if !view.media.camera => {
            Some("Your connection is poor, so your camera was turned off. The sound goes on.")
        }
        // They have turned it off themselves, or on again.
        Stage::Full | Stage::Reduced | Stage::AudioOnly => None,
    }
}

pub use aulora_client_calls::UNRUNG;

/// Before someone leaves a call to join another one.
pub const SWITCH: &str = "You’re in another call. Joining this one leaves it.";

/// For [`Refusal::InUse`], with a way to join and one to leave it at that.
#[must_use]
pub fn in_use(count: u64) -> String {
    aulora_client_connections::meeting::put_out(i64::try_from(count).unwrap_or(i64::MAX))
}

/// Someone calls. `place` is what the conversation is called.
#[must_use]
pub fn calling(caller: &str, place: Option<&str>) -> String {
    match place {
        // In a conversation of two, its name is the caller's.
        Some(place) if place != caller => format!("{caller} is calling in {place}."),
        _ => format!("{caller} is calling."),
    }
}

/// What doesn't work, while the call goes on.
#[must_use]
pub fn problem(problem: &Problem) -> &'static str {
    match problem {
        Problem::Microphone(why) => match why {
            DeviceError::Missing => "Nobody hears you, because no microphone was found.",
            DeviceError::Denied => {
                "Nobody hears you, because Aulora may not use the microphone. Allow it in the system’s settings."
            }
            DeviceError::Busy => "Nobody hears you, because another app has the microphone.",
            DeviceError::Failed(_) => "Nobody hears you, because the microphone didn’t start.",
        },
        Problem::Speaker(DeviceError::Missing) => {
            "You hear nothing, because no speakers or headphones were found."
        }
        Problem::Speaker(_) => "You hear nothing, because the sound didn’t start.",
        Problem::Camera(why) => match why {
            DeviceError::Missing => "The camera is off, because it isn’t there any more.",
            DeviceError::Denied => {
                "The camera is off, because Aulora may not use it. Allow it in the system’s settings."
            }
            DeviceError::Busy => "The camera is off, because another app has it.",
            DeviceError::Failed(_) => "The camera is off, because it didn’t start.",
        },
        Problem::BackgroundUnavailable => {
            "This version can’t hide your background yet, so everyone would see your room. The camera is off."
        }
        Problem::BackgroundTooSlow => {
            "This computer isn’t fast enough to cover your background. The camera is off, so nobody sees your room."
        }
        Problem::Share(why) => share(why),
        Problem::ShareSound(_) => "Your screen is shared without its sound.",
        Problem::NotPermitted(source) => match source {
            Source::Microphone => "You can listen here, but not speak.",
            Source::Camera => "You may not turn on your camera here.",
            Source::Share | Source::ShareSound => "You may not share your screen here.",
        },
        Problem::NotSent(source) => match source {
            Source::Microphone => "Nobody hears you at the moment. Trying again.",
            Source::Camera => "Nobody sees you at the moment. Trying again.",
            Source::Share | Source::ShareSound => "Nobody sees your screen at the moment.",
        },
        Problem::Connection(_) => "The call can’t be reached. Trying again.",
    }
}

/// Why a screen isn't shared any more, or never was.
#[must_use]
pub fn share(why: &ShareError) -> &'static str {
    match why {
        ShareError::Gone => "What you shared isn’t there any more.",
        ShareError::Denied => {
            "Aulora may not record the screen. Allow it in the system’s settings, and try again."
        }
        ShareError::Cancelled => "Nothing is shared.",
        ShareError::Replaced => "Someone else shared their screen, so yours isn’t shared any more.",
        ShareError::Disconnected => {
            "Your screen isn’t shared any more, because the call is connected anew. Share it again."
        }
        ShareError::Failed(_) => "Your screen isn’t shared, because that didn’t start.",
    }
}

#[must_use]
pub fn unsent(why: Unsent) -> &'static str {
    match why {
        Unsent::NoEngine => "This version of Aulora can’t make calls.",
        Unsent::NoAccount => "Nobody is signed in here.",
        Unsent::Busy(_) => "You’re in a call on another server. Leave it first.",
    }
}

#[must_use]
pub fn people_in(count: usize) -> String {
    match count {
        1 => "1 person".into(),
        many => format!("{many} people"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reduced_camera_is_explained_as_long_as_that_is_so() {
        let mut view = CallView::default();
        assert_eq!(reduced(&view), None);
        view.reduction = Stage::Reduced;
        assert_eq!(reduced(&view), None, "their camera is off anyway");
        view.media.camera = true;
        assert!(reduced(&view).unwrap().contains("a smaller picture"));
        view.reduction = Stage::AudioOnly;
        view.media.camera = false;
        assert!(reduced(&view).unwrap().contains("was turned off"));
    }

    #[test]
    fn being_put_out_says_by_what() {
        let mut view = CallView {
            notice: Some(Notice::Removed),
            ..CallView::default()
        };
        assert_eq!(notice(&view), Some("You were removed from the call."));
        view.put_out = Some(aulora_media::control::PutOut {
            because: PutOutBecause::Meeting,
            ask: vec![],
        });
        assert!(notice(&view).unwrap().starts_with("A meeting"));
    }
}
