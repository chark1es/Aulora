//! The foreground audio service, on synthetic sound.

use std::{thread::sleep, time::Duration};

use super::{
    accessibility::{BUTTON, audit},
    ensure,
};
use crate::phone::{APP, Outcome, Phone};

/// What the `audio` counter says. See `voice::report`.
const OFF: u64 = 0;
pub const LIVE: u64 = 1;
const PAUSED: u64 = 2;
const STOPPED: u64 = 3;
const STOPPING: u64 = 4;

// How another app can ask for the audio.
const AUDIOFOCUS_GAIN: i32 = 1;
const AUDIOFOCUS_GAIN_TRANSIENT: i32 = 2;

/// Answers one of Android's permission questions.
fn answer(phone: &Phone, question: &str, allow: bool) -> Outcome {
    let button = match (question, allow) {
        ("microphone", true) => "permission_allow_foreground_only_button",
        (_, true) => "permission_allow_button",
        (_, false) => "permission_deny_button",
    };
    phone.press_system(&format!("{button} for the {question}"), |node| {
        node.id.ends_with(button)
    })
}

fn start(phone: &Phone, microphone: bool, notifications: bool) -> Outcome {
    phone.fresh("")?;
    phone.press("Audio")?;
    phone.press("Start")?;
    answer(phone, "microphone", microphone)?;
    // The second question can reuse the first one's window.
    sleep(Duration::from_millis(1500));
    answer(phone, "notifications", notifications)
}

fn in_foreground(phone: &Phone) -> Outcome<bool> {
    let services = phone.shell(&format!("dumpsys activity services {APP}"))?;
    Ok(services.contains("VoiceService") && services.contains("isForeground=true"))
}

/// Waits for the streams to move, or to have stopped.
fn moves(phone: &Phone) -> Outcome {
    let before = phone.counters()?;
    phone.until_counter("played", |now| now > before["played"] + 24_000)?;
    phone.until_counter("recorded", |now| now > before["recorded"] + 24_000)?;
    Ok(())
}

/// Waits until audio is off. No look on the way may find it off with a stream that is
/// still there, because then the microphone was on after the app said that it wasn't.
pub fn off(phone: &Phone) -> Outcome {
    phone.until("the end of the audio", 20, || {
        let counters = phone.counters()?;
        let (audio, engines) = (counters["audio"], counters["engines"]);
        ensure!(
            engines == 0 || matches!(audio, LIVE | PAUSED | STOPPING),
            "audio is {audio}, and {engines} threads still have a stream"
        );
        Ok((audio == OFF).then_some(()))
    })
}

pub fn denied(phone: &Phone) -> Outcome {
    start(phone, false, false)?;
    phone.until_counter("audio", |now| now == STOPPED)?;
    phone.find_start("Aulora can’t use the microphone.")?;
    phone.find("Start")?;
    ensure!(!in_foreground(phone)?, "the service runs anyway");
    Ok(())
}

pub fn hidden(phone: &Phone) -> Outcome {
    start(phone, true, false)?;
    phone.until_counter("audio", |now| now == LIVE)?;
    phone.find_start("Notifications are off")?;
    moves(phone)?;
    // Again and again, as fast as a finger can. Two never run at once.
    for turn in 0..5 {
        phone.press("Stop")?;
        off(phone).map_err(|error| format!("turn {turn}: {error}"))?;
        phone.press("Start")?;
        phone.until_counter("audio", |now| now == LIVE)?;
        let engines = phone.counter("engines")?;
        ensure!(engines == 1, "turn {turn}: {engines} threads have a stream");
    }
    moves(phone)?;
    phone.press("Stop")?;
    off(phone)?;
    ensure!(!in_foreground(phone)?, "the service is still there");
    Ok(())
}

pub fn runs(phone: &Phone) -> Outcome {
    start(phone, true, true)?;
    phone.until_counter("audio", |now| now == LIVE)?;
    phone.find("Recording, and playing a test tone")?;
    moves(phone)?;
    ensure!(in_foreground(phone)?, "the service isn’t in the foreground");

    let outputs = phone.until_counter("outputs", |now| now >= 1)?;
    let mut controls = vec![("Back", BUTTON), ("Stop", BUTTON)];
    if outputs > 1 {
        controls.push(("Audio output", BUTTON));
    }
    audit(phone, "running audio", &controls)?;

    // Another app takes the audio for a moment, and gives it back.
    let other = phone.take_audio(AUDIOFOCUS_GAIN_TRANSIENT)?;
    phone.until_counter("audio", |now| now == PAUSED)?;
    phone.find("Paused while another app uses the audio")?;
    sleep(Duration::from_millis(500));
    let paused = phone.counter("recorded")?;
    sleep(Duration::from_secs(1));
    let still = phone.counter("recorded")?;
    ensure!(
        still == paused,
        "it recorded {} while paused",
        still - paused
    );
    other.give_back()?;
    phone.until_counter("audio", |now| now == LIVE)?;
    moves(phone)?;

    switches(phone, outputs)?;

    let counters = phone.counters()?;
    phone.note(&format!(
        "played {} and recorded {} samples, the tone was {} thousandths of the best block",
        counters["played"], counters["recorded"], counters["tone"]
    ))?;

    // Rotation and the home screen leave it running.
    phone.rotate(1)?;
    phone.find("Stop")?;
    phone.rotate(0)?;
    phone.shell("input keyevent KEYCODE_HOME")?;
    moves(phone)?;

    // Its notification ends it.
    phone.shell("cmd statusbar expand-notifications")?;
    phone.press_system("Stop on the notification", |node| {
        node.package == "com.android.systemui" && node.label().eq_ignore_ascii_case("stop")
    })?;
    off(phone)?;
    phone.shell("cmd statusbar collapse")?;
    ensure!(!in_foreground(phone)?, "the service is still there");
    phone.launch()?;
    phone.find("Audio is off")?;
    Ok(())
}

/// Goes to every output and back to the first. The counter is the number of the device
/// that Android says it uses, not of the one that the app asked for.
fn switches(phone: &Phone, outputs: u64) -> Outcome {
    if outputs == 1 {
        // There is nothing to switch, so nothing may offer it.
        phone.find_start("Output: ")?;
        ensure!(
            !phone.shows("Audio output")?,
            "it offers to switch between one output"
        );
        return phone.note("this device has one audio output, so switching wasn’t checked");
    }
    let first = phone.counter("output")?;
    let mut seen = vec![first];
    for turn in 1..=outputs {
        let last = phone.counter("output")?;
        phone.press("Audio output")?;
        let now = phone.until_counter("output", |now| now != last && now != 0)?;
        let state = phone.find("Audio output")?.state;
        ensure!(!state.is_empty(), "turn {turn}: the output has no name");
        seen.push(now);
        moves(phone)?;
    }
    ensure!(
        seen.last() == Some(&first),
        "{outputs} turns went to {seen:?}"
    );
    phone.note(&format!("switched through the outputs {seen:?}"))
}

pub fn taken_over(phone: &Phone) -> Outcome {
    start(phone, true, true)?;
    phone.until_counter("audio", |now| now == LIVE)?;
    let other = phone.take_audio(AUDIOFOCUS_GAIN)?;
    phone.until_counter("audio", |now| now == STOPPED)?;
    phone.find("Another app took over the audio")?;
    phone.until_counter("engines", |now| now == 0)?;
    other.give_back()?;
    // And it can start again. Android doesn't ask twice.
    phone.press("Start")?;
    phone.until_counter("audio", |now| now == LIVE)?;
    moves(phone)?;
    phone.press("Stop")?;
    off(phone)
}
