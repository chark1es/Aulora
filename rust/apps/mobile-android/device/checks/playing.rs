//! A film and a sound of a message, in the offline demo that the app has for the stores. Android
//! itself says whether anything plays, so a player that goes on behind a closed screen is
//! noticed.

use std::{thread::sleep, time::Duration};

use super::{
    accessibility::BUTTON,
    ensure, leaves_out,
    server::{begin, choose, press_button, sign_in},
};
use crate::phone::{APP, Outcome, Phone};

/// See `crates/screens/src/review.rs`.
const DEMO: &str = "demo.aulora.example";
/// How long both are, as the app writes it.
const LENGTH: &str = " / 0:30";

/// What Android's list of players has for this app.
#[derive(Clone, Debug, PartialEq)]
struct Player {
    /// The same for as long as it lives.
    id: String,
    is_started: bool,
}

/// The lines that Android has for the players of the app that runs now. Nothing of an app plays
/// after its process, but Android 16 has named a player that was older than the process.
fn lines(phone: &Phone) -> Outcome<Vec<String>> {
    let pid = phone.pid(APP)?.ok_or("the app has ended")?;
    let dump = phone.shell("dumpsys audio")?;
    let is_own = |line: &&str| {
        let place = line.split_once("u/pid:").map(|(_, rest)| rest);
        let process = place.and_then(|rest| rest.split(' ').next()?.split_once('/'));
        line.contains("android.media.MediaPlayer")
            && process.is_some_and(|(_, process)| process == pid.to_string())
    };
    Ok(dump.lines().filter(is_own).map(str::to_owned).collect())
}

fn player(line: &str) -> Option<Player> {
    // Android 10 writes them in another way.
    let new = line.split_once("AudioPlaybackConfiguration piid:");
    let new = new.map(|(_, rest)| rest);
    let rest = new.or_else(|| line.trim_start().strip_prefix("ID:"))?;
    Some(Player {
        id: rest.split(' ').next().unwrap_or_default().to_owned(),
        is_started: rest.contains("state:started"),
    })
}

fn players(phone: &Phone) -> Outcome<Vec<Player>> {
    let lines = lines(phone)?;
    Ok(lines.iter().filter_map(|line| player(line)).collect())
}

/// The one that plays. There may never be two.
fn started(phone: &Phone) -> Outcome<Option<Player>> {
    let lines = lines(phone)?;
    let all = lines.iter().filter_map(|line| player(line));
    let mut all: Vec<_> = all.filter(|player| player.is_started).collect();
    ensure!(all.len() < 2, "several play at once: {lines:#?}");
    Ok(all.pop())
}

fn is_playing(phone: &Phone, plays: bool) -> Outcome<Option<Player>> {
    let what = if plays {
        "a player that plays"
    } else {
        "silence"
    };
    phone.until(what, 20, || {
        let now = started(phone)?;
        Ok((now.is_some() == plays).then_some(now))
    })
}

/// In seconds, as the app writes it. A screen reader hears it in words.
fn position(phone: &Phone) -> Outcome<u32> {
    phone.until("the position", 15, || {
        let mut nodes = phone.app()?.into_iter();
        Ok(nodes.find_map(|node| {
            let (minutes, seconds) = node.text.strip_suffix(LENGTH)?.split_once(':')?;
            Some(minutes.parse::<u32>().ok()? * 60 + seconds.parse::<u32>().ok()?)
        }))
    })
}

fn open(phone: &Phone, file: &str, kind: &str) -> Outcome {
    let words = format!("{file}, {kind}, ");
    let row = phone.until(&format!("the message with {file}"), 20, || {
        let mut nodes = phone.app()?.into_iter();
        Ok(nodes.find(|node| node.label().contains(&words)))
    })?;
    phone.press(row.label())?;
    phone.press(&format!("Open {file}"))
}

/// Plays it, pauses it, and leaves its screen while it plays.
fn plays(phone: &Phone, (file, kind): (&str, &str), turns: bool) -> Outcome {
    open(phone, file, kind)?;
    ensure!(started(phone)?.is_none(), "it plays before anyone said so");
    press_button(phone, "Play")?;
    let first = is_playing(phone, true)?;
    if turns {
        // The same player goes on, and doesn't begin again.
        phone.rotate(1)?;
        let turned = started(phone)?;
        phone.rotate(0)?;
        ensure!(turned == first, "{first:?} became {turned:?} when turned");
        phone.picture("film")?;
    }
    phone.until("a second of it", 15, || {
        Ok((position(phone)? > 0).then_some(()))
    })?;

    press_button(phone, "Pause")?;
    is_playing(phone, false)?;
    let paused = position(phone)?;
    sleep(Duration::from_millis(2_500));
    let later = position(phone)?;
    ensure!(
        paused == later,
        "it went from {paused} to {later} in a pause"
    );

    press_button(phone, "Play")?;
    is_playing(phone, true)?;
    press_button(phone, "Back")?;
    is_playing(phone, false)?;
    // Its player is gone too, and not only quiet.
    phone.until("app without a player", 10, || {
        Ok(players(phone)?.is_empty().then_some(()))
    })?;
    // Back leads to the conversation. Whoever opens the file again begins anew.
    open(phone, file, kind)?;
    let play = phone.until("the button “Play”", 15, || {
        let mut nodes = phone.app()?.into_iter();
        Ok(nodes.find(|node| node.class == BUTTON && node.label() == "Play"))
    })?;
    ensure!(play.enabled, "nobody can play it again");
    let nodes = phone.app()?;
    let is_open = nodes.iter().any(|node| node.text.ends_with(LENGTH));
    ensure!(!is_open, "the player of the first time is still there");
    press_button(phone, "Back")
}

/// Both have their buttons in the message itself, and only one of them plays.
fn plays_in_its_row(phone: &Phone) -> Outcome {
    press_button(phone, "Play Sunrise.mp4")?;
    let film = is_playing(phone, true)?;
    // The same player goes on, as large as the window.
    press_button(phone, "Full screen")?;
    phone.press("Film")?;
    let full = is_playing(phone, true)?;
    ensure!(full == film, "{film:?} became {full:?} in the full screen");
    phone.picture("full-screen")?;
    press_button(phone, "Leave full screen")?;
    phone.until("the film in its message", 15, || {
        Ok((position(phone)? > 0).then_some(()))
    })?;
    press_button(phone, "Pause Sunrise.mp4")?;
    is_playing(phone, false)?;
    press_button(phone, "Play Sunrise.mp4")?;
    is_playing(phone, true)?;

    press_button(phone, "Play Waves.wav")?;
    phone.until("the sound in place of the film", 20, || {
        let now = started(phone)?;
        Ok((now.is_some() && now != film).then_some(()))
    })?;
    if !leaves_out("leave") {
        press_button(phone, "Back")?;
    }
    is_playing(phone, false)?;
    phone.until("app without a player", 10, || {
        Ok(players(phone)?.is_empty().then_some(()))
    })
}

pub fn stops_with_its_screen(phone: &Phone) -> Outcome {
    begin(phone)?;
    choose(phone, DEMO)?;
    sign_in(phone, "review@example.test", "any")?;
    let channel = phone.find_start("design")?;
    phone.press(channel.label())?;
    plays(phone, ("Sunrise.mp4", "Video"), true)?;
    plays(phone, ("Waves.wav", "Sound"), false)?;
    plays_in_its_row(phone)
}
