//! The foreground audio service, on synthetic sound.

use std::{thread::sleep, time::Duration};

use super::{
    accessibility::{BUTTON, audit},
    ensure,
};
use crate::phone::{APP, Outcome, Phone};

/// What the `audio` counter says. See `voice::report`.
const OFF: u64 = 0;
const LIVE: u64 = 1;
const PAUSED: u64 = 2;
const STOPPED: u64 = 3;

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
    phone.press("Stop")?;
    phone.until_counter("audio", |now| now == OFF)?;
    phone.until_counter("engines", |now| now == 0)?;
    ensure!(!in_foreground(phone)?, "the service is still there");
    Ok(())
}

pub fn runs(phone: &Phone) -> Outcome {
    start(phone, true, true)?;
    phone.until_counter("audio", |now| now == LIVE)?;
    phone.find("Recording, and playing a test tone")?;
    moves(phone)?;
    ensure!(in_foreground(phone)?, "the service isn’t in the foreground");

    let controls = [("Back", BUTTON), ("Stop", BUTTON), ("Audio output", BUTTON)];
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

    // The output has a name, and switching keeps the sound going.
    let output = phone.find("Audio output")?;
    ensure!(!output.state.is_empty(), "the output has no state");
    ensure!(phone.counter("outputs")? >= 1, "there is no output");
    phone.press("Audio output")?;
    phone.until("output after switching", 10, || {
        let nodes = phone.app()?;
        let output = nodes.iter().find(|node| node.label() == "Audio output");
        Ok(output.filter(|node| !node.state.is_empty()).map(|_| ()))
    })?;
    moves(phone)?;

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
    phone.until_counter("audio", |now| now == OFF)?;
    phone.until_counter("engines", |now| now == 0)?;
    phone.shell("cmd statusbar collapse")?;
    ensure!(!in_foreground(phone)?, "the service is still there");
    phone.launch()?;
    phone.find("Audio is off")?;
    Ok(())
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
    phone.until_counter("audio", |now| now == OFF)?;
    Ok(())
}
