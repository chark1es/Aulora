//! When audio runs, waits and ends. Android reports focus and devices as
//! numbers, which only this file interprets.

/// Values of public constants in `AudioManager`.
const FOCUS_GAIN: i32 = 1;
const FOCUS_LOSS: i32 = -1;
const FOCUS_LOSS_TRANSIENT: i32 = -2;
const FOCUS_LOSS_TRANSIENT_CAN_DUCK: i32 = -3;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Off,
    Live,
    /// Another app has the audio for now.
    Interrupted,
    /// It ended or never started, for a reason worth showing.
    Stopped(Reason),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    MicrophoneDenied,
    /// Another app has the audio, such as a phone call.
    Busy,
    /// Another app took the audio and won't give it back.
    TakenOver,
    Failed,
}

/// What the audio thread should do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Run,
    Pause,
    Stop,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Voice {
    pub phase: Phase,
    /// `AudioDeviceInfo` type of the output, while there is one.
    pub output: Option<i32>,
    /// How many outputs there are to choose from.
    pub outputs: usize,
    /// The person turned notifications off, so there is no shortcut to the call.
    pub hidden: bool,
}

impl Voice {
    pub fn is_on(&self) -> bool {
        matches!(self.phase, Phase::Live | Phase::Interrupted)
    }

    /// Speech that keeps playing quietly under another app can't be followed, so
    /// a request to duck pauses it too.
    pub fn focus(&mut self, change: i32) -> Option<Order> {
        if !self.is_on() {
            return None;
        }
        let (phase, order) = match change {
            FOCUS_GAIN => (Phase::Live, Order::Run),
            FOCUS_LOSS_TRANSIENT | FOCUS_LOSS_TRANSIENT_CAN_DUCK => {
                (Phase::Interrupted, Order::Pause)
            }
            FOCUS_LOSS => (Phase::Stopped(Reason::TakenOver), Order::Stop),
            _ => return None,
        };
        self.phase = phase;
        Some(order)
    }

    pub fn status(&self) -> &'static str {
        match self.phase {
            Phase::Off => "Audio is off",
            Phase::Live => "Recording, and playing a test tone",
            Phase::Interrupted => "Paused while another app uses the audio",
            Phase::Stopped(Reason::MicrophoneDenied) => {
                "Aulora can’t use the microphone. Allow it in Android’s settings."
            }
            Phase::Stopped(Reason::Busy) => "Another app is using the audio. Try again later.",
            Phase::Stopped(Reason::TakenOver) => "Another app took over the audio",
            Phase::Stopped(Reason::Failed) => "The audio stopped working",
        }
    }
}

/// The name of an `AudioDeviceInfo` type.
pub fn output_name(kind: i32) -> &'static str {
    match kind {
        1 => "Phone",
        2 | 24 => "Speaker",
        3 | 4 | 5 => "Wired headset",
        7 | 8 | 26 | 27 => "Bluetooth",
        11 | 12 | 22 => "USB headset",
        23 | 33 => "Hearing aid",
        _ => "Other output",
    }
}

/// Which of the outputs to use first: something the person put on or plugged in,
/// then the speaker.
pub fn preferred(kinds: &[i32]) -> Option<usize> {
    let rank = |kind: i32| match output_name(kind) {
        "Hearing aid" => 0,
        "Bluetooth" => 1,
        "Wired headset" | "USB headset" => 2,
        "Speaker" => 3,
        "Phone" => 4,
        _ => 5,
    };
    (0..kinds.len()).min_by_key(|&index| rank(kinds[index]))
}

/// The output after the current one, around the end.
pub fn next(ids: &[i32], current: Option<i32>) -> Option<usize> {
    let at = current.and_then(|current| ids.iter().position(|&id| id == current));
    match at {
        _ if ids.is_empty() => None,
        Some(at) => Some((at + 1) % ids.len()),
        None => Some(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn live() -> Voice {
        Voice {
            phase: Phase::Live,
            ..Voice::default()
        }
    }

    #[test]
    fn a_short_interruption_pauses_and_resumes() {
        for loss in [FOCUS_LOSS_TRANSIENT, FOCUS_LOSS_TRANSIENT_CAN_DUCK] {
            let mut voice = live();
            assert_eq!(voice.focus(loss), Some(Order::Pause));
            assert_eq!(voice.phase, Phase::Interrupted);
            assert!(voice.is_on());
            assert_eq!(voice.focus(FOCUS_GAIN), Some(Order::Run));
            assert_eq!(voice.phase, Phase::Live);
        }
    }

    #[test]
    fn a_takeover_ends_it_and_late_changes_do_nothing() {
        let mut voice = live();
        assert_eq!(voice.focus(FOCUS_LOSS), Some(Order::Stop));
        assert_eq!(voice.phase, Phase::Stopped(Reason::TakenOver));
        for change in [FOCUS_GAIN, FOCUS_LOSS, FOCUS_LOSS_TRANSIENT, 99] {
            assert_eq!(voice.focus(change), None);
        }
        assert_eq!(Voice::default().focus(FOCUS_GAIN), None);
        assert_eq!(live().focus(99), None);
    }

    #[test]
    fn plugging_something_in_wins_over_the_speaker() {
        assert_eq!(preferred(&[]), None);
        assert_eq!(preferred(&[1, 2]), Some(1));
        assert_eq!(preferred(&[1, 2, 22]), Some(2));
        assert_eq!(preferred(&[2, 3, 7]), Some(2));
        assert_eq!(preferred(&[2, 26, 23]), Some(2));
    }

    #[test]
    fn switching_goes_around_and_survives_an_unplugged_output() {
        assert_eq!(next(&[], Some(4)), None);
        assert_eq!(next(&[4, 9], Some(4)), Some(1));
        assert_eq!(next(&[4, 9], Some(9)), Some(0));
        assert_eq!(next(&[4, 9], Some(7)), Some(0));
        assert_eq!(next(&[4], Some(4)), Some(0));
    }
}
