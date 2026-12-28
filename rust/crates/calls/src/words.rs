//! What every app says about a call that the engine runs. In one place, because people
//! compare them.

use aulora_media::{
    control::{PutOutBecause, Refusal},
    engine::{CallView, Phase},
    session::Notice,
};

use crate::Unsent;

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
