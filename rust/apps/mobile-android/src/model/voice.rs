//! When audio runs, waits and ends. Android reports focus and devices as
//! numbers, which only this file interprets.

use aulora_screens::calling::Sound;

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
    /// Told to stop. The microphone may still be on until the audio thread is done.
    Stopping,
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
    /// Android didn't let it start, such as from the background.
    Refused,
    Failed,
}

/// What the audio thread should do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Run,
    Pause,
    Stop,
}

/// Where the sound goes: the number of an `AudioDeviceInfo`, and its type. There can be
/// two of one type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Output {
    pub id: i32,
    pub kind: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Voice {
    pub phase: Phase,
    /// The one that Android says it uses, whatever was asked for.
    pub output: Option<Output>,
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
            Phase::Stopping => "Turning the audio off…",
            Phase::Stopped(Reason::MicrophoneDenied) => {
                "Aulora can’t use the microphone. Allow it in Android’s settings."
            }
            Phase::Stopped(Reason::Busy) => "Another app is using the audio. Try again later.",
            Phase::Stopped(Reason::TakenOver) => "Another app took over the audio",
            Phase::Stopped(Reason::Refused) => {
                "Android didn’t let the audio start. Open Aulora and try again."
            }
            Phase::Stopped(Reason::Failed) => "The audio stopped working",
        }
    }
}

/// What a change of the audio focus means for a call. The same as in [`Voice::focus`].
pub fn sound(change: i32) -> Option<Sound> {
    match change {
        FOCUS_GAIN => Some(Sound::Returned),
        FOCUS_LOSS_TRANSIENT | FOCUS_LOSS_TRANSIENT_CAN_DUCK => Some(Sound::Interrupted),
        FOCUS_LOSS => Some(Sound::Ended),
        _ => None,
    }
}

/// The name of an `AudioDeviceInfo` type.
pub fn output_name(kind: i32) -> &'static str {
    match kind {
        1 => "Phone",
        2 | 24 => "Speaker",
        3..=5 => "Wired headset",
        7 | 8 | 26 | 27 => "Bluetooth",
        11 | 12 | 22 => "USB headset",
        23 | 33 => "Hearing aid",
        _ => "Other output",
    }
}

fn rank(kind: i32) -> i32 {
    match output_name(kind) {
        "Hearing aid" => 0,
        "Bluetooth" => 1,
        "Wired headset" | "USB headset" => 2,
        "Speaker" => 3,
        "Phone" => 4,
        _ => 5,
    }
}

/// Which output the person means, as devices come and go.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    /// The one that they chose, until it is gone.
    pub picked: Option<i32>,
    /// Something at their ear went away. What they heard there must not come out of the
    /// speaker.
    private: bool,
}

impl Choice {
    /// Which of `outputs` to use. First what they picked, then something that they put on
    /// or plugged in, then the speaker, or the phone at the ear once it was private.
    pub fn among(&mut self, outputs: &[Output], current: Option<Output>) -> Option<usize> {
        let there = |id: i32| outputs.iter().position(|output| output.id == id);
        if let Some(at) = self.picked.and_then(there) {
            return Some(at);
        }
        self.picked = None;
        if let Some(gone) = current.filter(|current| there(current.id).is_none()) {
            self.private |= rank(gone.kind) < rank(SPEAKER);
        }
        (0..outputs.len()).min_by_key(|&index| match rank(outputs[index].kind) {
            4 if self.private => 3,
            3 if self.private => 4,
            rank => rank,
        })
    }
}

// Values of public constants in `AudioDeviceInfo`.
const EARPIECE: i32 = 1;
pub const SPEAKER: i32 = 2;
/// A Bluetooth headset, as far as it is for speech.
pub const BLUETOOTH: i32 = 7;
const WIRED: [i32; 5] = [3, 4, 11, 12, 22];

/// Which of all outputs a call can use, before Android 12 says so itself. Something that
/// is plugged in replaces the earpiece.
pub fn for_speech(all: &[Output]) -> Vec<Output> {
    let is_wired = |output: &Output| WIRED.contains(&output.kind);
    let plugged = all.iter().any(is_wired);
    let mut found: Vec<Output> = Vec::new();
    for output in all {
        let usable = is_wired(output)
            || matches!(output.kind, SPEAKER | BLUETOOTH)
            || (output.kind == EARPIECE && !plugged);
        // Android lists some devices once for each way to reach them, and has one switch.
        if usable && found.iter().all(|other| other.kind != output.kind) {
            found.push(*output);
        }
    }
    found
}

/// Which of those is in use, by the two switches that there were.
pub fn in_use(outputs: &[Output], speaker: bool, bluetooth: bool) -> Option<Output> {
    let of = |kind: i32| outputs.iter().find(|output| output.kind == kind).copied();
    if speaker {
        return of(SPEAKER);
    }
    if bluetooth && let Some(output) = of(BLUETOOTH) {
        return Some(output);
    }
    let private = outputs.iter().find(|o| WIRED.contains(&o.kind)).copied();
    // A tablet has only its speaker.
    private.or_else(|| of(EARPIECE)).or_else(|| of(SPEAKER))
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
    fn a_call_waits_for_a_phone_call_and_ends_for_what_stays() {
        assert_eq!(sound(FOCUS_LOSS_TRANSIENT), Some(Sound::Interrupted));
        assert_eq!(
            sound(FOCUS_LOSS_TRANSIENT_CAN_DUCK),
            Some(Sound::Interrupted)
        );
        assert_eq!(sound(FOCUS_GAIN), Some(Sound::Returned));
        assert_eq!(sound(FOCUS_LOSS), Some(Sound::Ended));
        assert_eq!(sound(99), None);
    }

    fn outputs(kinds: &[i32]) -> Vec<Output> {
        let numbered = (10..).zip(kinds);
        numbered.map(|(id, &kind)| Output { id, kind }).collect()
    }

    #[test]
    fn plugging_something_in_wins_over_the_speaker() {
        for (kinds, wanted) in [
            (&[][..], None),
            (&[1, 2], Some(1)),
            (&[1, 2, 22], Some(2)),
            (&[2, 3, 7], Some(2)),
            (&[2, 26, 23], Some(2)),
        ] {
            let found = Choice::default().among(&outputs(kinds), None);
            assert_eq!(found, wanted, "{kinds:?}");
        }
    }

    #[test]
    fn unplugging_a_headset_never_turns_the_speaker_on() {
        let all = outputs(&[1, 2, 3]);
        let mut choice = Choice::default();
        assert_eq!(choice.among(&all, None), Some(2));
        // The headset is gone, and it stays private however often devices change.
        assert_eq!(choice.among(&all[..2], Some(all[2])), Some(0));
        assert_eq!(choice.among(&all[..2], Some(all[0])), Some(0));
        // Until they ask for the speaker themselves.
        choice.picked = Some(all[1].id);
        assert_eq!(choice.among(&all[..2], Some(all[0])), Some(1));
        // A tablet has nothing to hold to the ear.
        assert_eq!(choice.among(&[], Some(all[1])), None);
    }

    #[test]
    fn older_versions_follow_the_switches_and_the_plug() {
        // An earpiece, the speaker, Bluetooth for music, and a doubled one for speech.
        let all = outputs(&[1, 2, 8, 7, 7]);
        let speech = for_speech(&all);
        assert_eq!(speech, [all[0], all[1], all[3]]);
        assert_eq!(in_use(&speech, false, false), Some(all[0]));
        assert_eq!(in_use(&speech, true, false), Some(all[1]));
        assert_eq!(in_use(&speech, false, true), Some(all[3]));
        // Bluetooth is still switched on, and its headset has gone.
        assert_eq!(in_use(&speech[..2], false, true), Some(all[0]));
        // A headset takes the place of the earpiece.
        let plugged = outputs(&[1, 2, 3]);
        let speech = for_speech(&plugged);
        assert_eq!(speech, plugged[1..]);
        assert_eq!(in_use(&speech, false, false), Some(plugged[2]));
        let tablet = outputs(&[2]);
        assert_eq!(in_use(&for_speech(&tablet), false, false), Some(tablet[0]));
        assert_eq!(in_use(&[], false, false), None);
    }

    #[test]
    fn of_two_outputs_of_one_type_the_picked_one_counts() {
        let two = outputs(&[7, 7]);
        let mut choice = Choice {
            picked: Some(two[1].id),
            ..Choice::default()
        };
        assert_eq!(choice.among(&two, Some(two[0])), Some(1));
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
