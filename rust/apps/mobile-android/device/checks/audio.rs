//! The foreground audio service, on synthetic sound.

use std::{thread::sleep, time::Duration};

use super::{
    accessibility::{BUTTON, audit},
    ensure,
};
use crate::{
    android::since,
    phone::{ACTION_CLICK, ACTION_EXPAND, APP, Node, Outcome, Phone},
};

/// What the `audio` counter says. See `voice::report`.
const OFF: u64 = 0;
pub const LIVE: u64 = 1;
const PAUSED: u64 = 2;
const STOPPED: u64 = 3;
const STOPPING: u64 = 4;

// How another app can ask for the audio.
const AUDIOFOCUS_GAIN: i32 = 1;
const AUDIOFOCUS_GAIN_TRANSIENT: i32 = 2;

/// What the button that switches the output is called.
const SWITCH: &str = "Audio output";

/// Answers one of Android's permission questions.
pub fn answer(phone: &Phone, question: &str, allow: bool) -> Outcome {
    let button = match (question, allow) {
        // Android 11 was the first to offer it for one time only.
        ("microphone" | "camera", true) if since(30) => "permission_allow_foreground_only_button",
        (_, true) => "permission_allow_button",
        (_, false) => "permission_deny_button",
    };
    // Android puts one question after the other into the same window, and a press while they
    // change is lost. So this waits for the words, and until they are gone.
    let words = match question {
        "microphone" => "record audio",
        "camera" => "take pictures",
        _ => "send you notifications",
    };
    let mut asked = false;
    phone.until(&format!("answer about the {question}"), 30, || {
        let nodes = phone.nodes(None)?;
        if !nodes.iter().any(|node| node.label().contains(words)) {
            return Ok(asked.then_some(()));
        }
        asked = true;
        phone.act(None, |node| node.id.ends_with(button), ACTION_CLICK, None)?;
        sleep(Duration::from_millis(700));
        Ok(None)
    })
}

fn start(phone: &Phone, microphone: bool, notifications: bool) -> Outcome {
    phone.fresh("")?;
    // Before Android 13 nobody is asked, and people turn them off in the settings.
    let asks = since(33);
    if !asks && !notifications {
        turn_off_notifications(phone)?;
    }
    phone.press("Audio")?;
    phone.press("Start")?;
    answer(phone, "microphone", microphone)?;
    if !asks || !microphone {
        return Ok(());
    }
    // Sound doesn't wait for the second answer.
    phone.until_counter("audio", |now| now == LIVE)?;
    answer(phone, "notifications", notifications)
}

/// As a person does it. `Phone::fresh` turns them on again, with all the app's data.
fn turn_off_notifications(phone: &Phone) -> Outcome {
    phone.shell(&format!(
        "am start -W -a android.settings.APP_NOTIFICATION_SETTINGS \
         --es android.provider.extra.APP_PACKAGE {APP}"
    ))?;
    phone.press_system("the switch for all notifications", |node| {
        node.package == "com.android.settings" && node.id.ends_with("/switch_bar")
    })?;
    phone.launch()
}

/// The button that switches the output, and the output that it names. Before Android 11
/// a button has no state of its own, so its name has both.
fn switch(phone: &Phone) -> Outcome<(String, String)> {
    let node = phone.find_start(SWITCH)?;
    let label = node.label().to_owned();
    let output = match label.strip_prefix(SWITCH) {
        Some("") | None => node.state,
        Some(rest) => rest.trim_start_matches(", ").to_owned(),
    };
    Ok((label, output))
}

pub fn in_foreground(phone: &Phone) -> Outcome<bool> {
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
        controls.push((SWITCH, BUTTON));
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
    let is_stop = |node: &Node| {
        node.package == "com.android.systemui" && node.label().eq_ignore_ascii_case("stop")
    };
    phone.until("Stop on the notification", 20, || {
        if phone.act(None, is_stop, ACTION_CLICK, None)? == Some(true) {
            return Ok(Some(()));
        }
        // Android 10 shows only the first notification with its buttons, and that can be one
        // of its own. That one can offer to unfold without ever doing it.
        unfold(phone, "Audio is on")?;
        Ok(None)
    })?;
    off(phone)?;
    phone.shell("cmd statusbar collapse")?;
    ensure!(!in_foreground(phone)?, "the service is still there");
    phone.launch()?;
    phone.find("Audio is off")?;
    Ok(())
}

/// Unfolds the notification with this title, if it is folded. Its row is the smallest thing
/// around the title that can.
pub fn unfold(phone: &Phone, title: &str) -> Outcome {
    const SHADE: Option<&str> = Some("com.android.systemui");
    let nodes = phone.nodes(SHADE)?;
    let Some(title) = nodes.iter().find(|node| node.label() == title) else {
        return Ok(());
    };
    let around = nodes
        .iter()
        .filter(|node| node.can(ACTION_EXPAND) && node.bounds.contains(title.bounds));
    if let Some(row) = around.min_by_key(|node| node.bounds.height()) {
        let own = |node: &Node| node.can(ACTION_EXPAND) && node.bounds == row.bounds;
        phone.act(SHADE, own, ACTION_EXPAND, None)?;
    }
    Ok(())
}

/// Goes to every output and back to the first. The counter is the number of the device
/// that Android says it uses, not of the one that the app asked for.
fn switches(phone: &Phone, outputs: u64) -> Outcome {
    if outputs == 1 {
        // There is nothing to switch, so nothing may offer it.
        phone.find_start("Output: ")?;
        let nodes = phone.app()?;
        ensure!(
            !nodes.iter().any(|node| node.label().starts_with(SWITCH)),
            "it offers to switch between one output"
        );
        return phone.note("this device has one audio output, so switching wasn’t checked");
    }
    let first = phone.counter("output")?;
    let mut seen = vec![first];
    for turn in 1..=outputs {
        let last = phone.counter("output")?;
        let (button, _) = switch(phone)?;
        phone.press(&button)?;
        let now = phone.until_counter("output", |now| now != last && now != 0)?;
        let (_, name) = switch(phone)?;
        ensure!(!name.is_empty(), "turn {turn}: the output has no name");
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
