//! What every app says about a call that the engine runs. In one place, because people
//! compare them.

use aulora_media::{
    control::{PutOutBecause, Refusal},
    engine::{CallView, Phase},
    session::{Notice, TranscriptNotice},
    transcriber::{StoppedBecause, TranscriberState},
};

use crate::Unsent;

/// The question while the view has `elsewhere`.
pub const ELSEWHERE: &str = "You’re in a call on another device. Move it here?";

/// Stands there as long as the view has a `transcription`, with [`own_voice`] and
/// [`unheard`] below it. Only once all of it is drawn has the notice been shown.
pub const TRANSCRIBED: &str = "This call is being transcribed.";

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
            StoppedBecause::Unsupported => "What you say on this device isn’t written down.",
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
