//! Real calls, with the real server and LiveKit. The other person is Mira, whom
//! `device/server/mira.mjs` plays in a browser. She does what she is told over a line, and says
//! what the server tells her about this phone and what arrives from it.

use std::{
    io::{self, Read, Write},
    net::TcpStream,
    thread::sleep,
    time::Duration,
};

use serde_json::{Value, json};

use super::{
    accessibility::{BUTTON, audit},
    audio::{answer, in_foreground, unfold},
    ensure,
    server::{HER_ROW, MESSAGE, field, open, press_button, press_row, signed_in},
};
use crate::{
    android::since,
    phone::{ACTION_CLICK, APP, MAIN, Node, Outcome, Phone},
};

const LINE: &str = "127.0.0.1:38445";
const HER: &str = "Mira Solen";
/// What a screen reader says for her picture.
const HER_CAMERA: &str = "Mira Solen, camera";

/// Has Mira do something.
fn mira(wish: &str) -> Outcome<Value> {
    let talk = || -> io::Result<String> {
        let mut line = TcpStream::connect(LINE)?;
        line.set_read_timeout(Some(Duration::from_secs(60)))?;
        writeln!(line, "{wish}")?;
        let mut answer = String::new();
        line.read_to_string(&mut answer)?;
        Ok(answer)
    };
    let answer = talk().map_err(|error| format!("Mira doesn’t answer to “{wish}”: {error}"))?;
    let answer: Value =
        serde_json::from_str(&answer).map_err(|error| format!("“{answer}”: {error}"))?;
    match answer["error"].as_str() {
        Some(error) => Err(format!("Mira, “{wish}”: {error}")),
        None => Ok(answer),
    }
}

/// Waits until it is for Mira as `wanted` says.
fn until_she(phone: &Phone, what: &str, wanted: impl Fn(&Value) -> bool) -> Outcome<Value> {
    until_wish(phone, "look", what, wanted)
}

/// The same for the phone's camera.
fn until_she_sees(phone: &Phone, what: &str, wanted: impl Fn(&Value) -> bool) -> Outcome<Value> {
    until_wish(phone, "watch", what, wanted)
}

fn until_wish(
    phone: &Phone,
    wish: &str,
    what: &str,
    wanted: impl Fn(&Value) -> bool,
) -> Outcome<Value> {
    let mut last = Value::Null;
    let seen = phone.until(what, 40, || {
        last = mira(wish)?;
        Ok(wanted(&last).then(|| last.clone()))
    });
    seen.map_err(|error| format!("Mira has {last}: {error}"))
}

/// The phone is in the call, for the server and for LiveKit, and its sound arrives.
fn is_heard(now: &Value) -> bool {
    now["people"] == 1
        && now["muted"] == false
        && now["mutedThere"] == false
        && now["packets"].as_i64() > Some(0)
}

/// Whether Android plays the sound of a call for any app.
fn plays(phone: &Phone) -> Outcome<bool> {
    let audio = phone.shell("dumpsys audio")?;
    Ok(audio
        .lines()
        .any(|line| line.contains("USAGE_VOICE_COMMUNICATION") && line.contains("state:started")))
}

fn until_plays(phone: &Phone, wanted: bool) -> Outcome {
    let what = if wanted {
        "sound of the call"
    } else {
        "end of the call’s sound"
    };
    phone.until(what, 20, || Ok((plays(phone)? == wanted).then_some(())))
}

/// Her row on the screen of the call. The title has her name too.
fn sees_her(phone: &Phone, label: &str) -> Outcome {
    phone.until(&format!("row “{label}”"), 30, || {
        let mut nodes = phone.app()?.into_iter();
        Ok(nodes
            .find(|node| !node.heading && node.label() == label)
            .map(drop))
    })
}

fn allow(phone: &Phone) -> Outcome {
    answer(phone, "microphone", true)?;
    if since(33) {
        answer(phone, "notifications", true)?;
    }
    Ok(())
}

/// What decides nothing. An emulator's microphone has never heard anything here, and nobody has
/// looked yet whether its speaker can be heard.
fn note_tones(phone: &Phone, heard: &Value) -> Outcome {
    let speaker = mira("speaker").unwrap_or_else(|error| json!({ "samples": error }));
    phone.note(&format!(
        "from the phone Mira hears {} Hz at {} dB, and of the emulator’s speaker {} thousandths \
         are her tone, in {} samples",
        heard["hertz"], heard["decibels"], speaker["tone"], speaker["samples"]
    ))
}

fn leaves(phone: &Phone) -> Outcome {
    press_button(phone, "Leave call")?;
    until_she(phone, "the end for Mira", |now| {
        now["people"] == 0 && now["packets"] == 0
    })?;
    until_plays(phone, false)?;
    phone.until("the end of the service", 20, || {
        let is_over = phone.counters_of(MAIN)?["call"] == 0 && !in_foreground(phone)?;
        Ok(is_over.then_some(()))
    })?;
    mira("leave").map(drop)
}

/// A new phone, and nobody in a call. A check that failed can have left one, and the server
/// would keep that seat for over a minute. Mira ends it first, because this can ring.
fn begins(phone: &Phone) -> Outcome {
    mira("end")?;
    signed_in(phone)
}

/// Theo calls from the phone, and Mira comes.
pub fn calls(phone: &Phone) -> Outcome {
    begins(phone)?;
    ensure!(!plays(phone)?, "something plays before there is a call");
    press_row(phone, HER_ROW)?;
    field(phone, MESSAGE)?;
    press_button(phone, "Call")?;
    allow(phone)?;
    phone.find("Leave call")?;

    let came = mira("enter")?;
    ensure!(
        came["created"] == false,
        "Mira found no call, so the server doesn’t know of the phone’s"
    );
    sees_her(phone, HER)?;
    let heard = until_she(phone, "the phone’s sound", is_heard)?;
    until_plays(phone, true)?;
    // LiveKit has a certificate that only Android could judge.
    let counters = phone.counters_of(MAIN)?;
    ensure!(
        counters["cert_calls"] > 0,
        "nobody looked at LiveKit’s certificate"
    );
    ensure!(counters["call"] == 1, "the app doesn’t hold the sound");
    ensure!(in_foreground(phone)?, "the service isn’t in the foreground");
    let controls = [("Back", BUTTON), ("Mute", BUTTON), ("Leave call", BUTTON)];
    audit(phone, "a call", &controls)?;
    phone.picture("call")?;
    note_tones(phone, &heard)?;

    press_button(phone, "Mute")?;
    until_she(phone, "the phone muted", |now| {
        now["people"] == 1 && now["muted"] == true && now["mutedThere"] == true
    })?;
    press_button(phone, "Unmute")?;
    until_she(phone, "the phone’s sound again", is_heard)?;

    // Android takes the microphone from an app in the background, unless its service has it.
    phone.shell("input keyevent KEYCODE_HOME")?;
    sleep(Duration::from_secs(10));
    until_she(phone, "the phone’s sound from the background", is_heard)?;
    until_plays(phone, true)?;
    open(phone)?;
    phone.find("Leave call")?;
    leaves(phone)
}

/// What her camera sees, 0xRRGGBB. `mira.mjs` has it too.
const HER_GREEN: u32 = 0x00_c800;

/// Waits until her camera's green is on the screen, and not only a place for it. It has to be that
/// very green, but for what two conversions and the encoder take away.
fn sees_green(phone: &Phone, when: &str) -> Outcome<Node> {
    sees_color(phone, when, |now| steps(now, HER_GREEN) <= CLOSE)
}

/// The same, once she stands still. Android turns the screen and makes a window larger over a
/// moment, and says all the while where everything is just then.
fn stands_in_green(phone: &Phone, when: &str) -> Outcome<Node> {
    let mut last = sees_green(phone, when)?.bounds;
    phone.until(&format!("camera that stands still, {when}"), 20, || {
        sleep(Duration::from_millis(500));
        let mut nodes = phone.app()?.into_iter();
        let Some(her) = nodes.find(|node| node.label() == HER_CAMERA) else {
            return Ok(None);
        };
        let before = std::mem::replace(&mut last, her.bounds);
        Ok((her.bounds == before).then_some(her))
    })
}

/// How many steps of 255 a color may be off.
const CLOSE: u8 = 8;

fn steps(one: u32, other: u32) -> u8 {
    let parts = one.to_be_bytes().into_iter().zip(other.to_be_bytes());
    parts.fold(0, |most, (one, other)| most.max(one.abs_diff(other)))
}

fn sees_color(phone: &Phone, when: &str, is_it: impl Fn(u32) -> bool) -> Outcome<Node> {
    let mut last = 0;
    let seen = phone.until(&format!("right color of her camera, {when}"), 40, || {
        let mut nodes = phone.app()?.into_iter();
        let Some(place) = nodes.find(|node| node.label() == HER_CAMERA) else {
            return Ok(None);
        };
        let (x, y) = place.bounds.center();
        last = phone.pixel(x, y)?;
        Ok(is_it(last).then_some(place))
    });
    seen.map_err(|error| format!("the last color was {last:06x}: {error}"))
}

/// Her camera comes, stays when someone turns the phone or leaves the app, and goes.
pub fn sees(phone: &Phone) -> Outcome {
    begins(phone)?;
    press_row(phone, HER_ROW)?;
    field(phone, MESSAGE)?;
    press_button(phone, "Call")?;
    allow(phone)?;
    mira("enter")?;
    sees_her(phone, HER)?;
    ensure!(
        !phone.shows(HER_CAMERA)?,
        "there is a place for a camera that is off"
    );
    mira("camera")?;
    let place = stands_in_green(phone, "upright")?;
    phone.picture("camera")?;
    audit(
        phone,
        "a camera",
        &[(HER_CAMERA, BUTTON), ("Leave call", BUTTON)],
    )?;
    // Android makes all views anew then. The buttons have to stay within reach.
    phone.rotate(1)?;
    let turned = stands_in_green(phone, "sideways")?;
    phone.picture("camera-sideways")?;
    phone.find("Leave call")?;
    ensure!(
        turned.bounds != place.bounds,
        "the phone wasn’t turned, or the picture stayed where it was"
    );
    phone.rotate(0)?;
    let place = stands_in_green(phone, "upright again")?;

    // Behind another app Android keeps her in a small window, with nothing else of ours in it.
    phone.shell("input keyevent KEYCODE_HOME")?;
    let small = phone.until("the small window", 20, || {
        let mut nodes = phone.app()?.into_iter();
        let her = nodes.find(|node| node.label() == HER_CAMERA);
        Ok(her.filter(|her| her.bounds.width() * 4 < place.bounds.width() * 3))
    })?;
    sees_green(phone, "in the small window")?;
    phone.picture("camera-small")?;
    ensure!(
        !phone.shows("Leave call")? && !phone.shows("You")?,
        "the small window, {:?}, has the whole screen in it",
        small.bounds
    );
    until_she(phone, "the phone’s sound from the small window", is_heard)?;
    open(phone)?;
    phone.find("Leave call")?;
    // The window grows for a moment, with everything in it.
    let mut now = None;
    let back = phone.until("her old place", 20, || {
        let mut nodes = phone.app()?.into_iter();
        now = nodes
            .find(|node| node.label() == HER_CAMERA)
            .map(|her| her.bounds);
        Ok((now == Some(place.bounds)).then_some(()))
    });
    back.map_err(|error| {
        let before = place.bounds;
        format!("she is at {now:?} now, and was at {before:?}: {error}")
    })?;
    sees_green(phone, "in the app again")?;
    mira("dark")?;
    phone.until("end of her camera", 20, || {
        Ok((!phone.shows(HER_CAMERA)?).then_some(()))
    })?;
    sees_her(phone, HER)?;

    // A canvas comes in BT.709 from 0 to 255, and LiveKit's Rust part doesn't pass that on. So
    // this isn't her green, and only the report says what it is: BACKLOG.md, “Colors of a call
    // that aren't BT.601”.
    mira("canvas")?;
    let place = sees_color(phone, "painted", |now| {
        let [_, red, green, blue] = now.to_be_bytes();
        green > 150 && red < 90 && blue < 90
    })?;
    let (x, y) = place.bounds.center();
    phone.note(&format!(
        "{HER_GREEN:06x}, painted in her browser, is {:06x} on the phone",
        phone.pixel(x, y)?
    ))?;

    // She takes another camera, and the one before says goodbye only after that. The black shows
    // that pictures still come, because the last one would stay on the screen.
    mira("second")?;
    sees_green(phone, "of her other camera")?;
    mira("only")?;
    sees_color(phone, "in the dark", |now| steps(now, 0) <= CLOSE)?;
    mira("dark")?;
    leaves(phone)
}

/// What is shared, from left to right. `mira.mjs` has the same.
const COLORS: [u32; 4] = [0x00_0000, 0xff_ffff, HER_GREEN, 0x80_8080];
const HER_SCREEN: &str = "Mira Solen’s screen";

/// The four colors on the phone, once they stand still. `size` is that of the shared picture,
/// which is there in full, in the middle of its place.
fn four_colors(phone: &Phone, size: (f64, f64)) -> Outcome<Vec<u32>> {
    let mut last = Vec::new();
    let seen = phone.until("four colors that stand still", 60, || {
        // An encoder makes a picture better for a while after it has come.
        sleep(Duration::from_secs(1));
        let mut nodes = phone.app()?.into_iter();
        let Some(place) = nodes.find(|node| node.label() == HER_SCREEN) else {
            return Ok(None);
        };
        let (x, y) = place.bounds.center();
        let (width, height) = (place.bounds.width(), place.bounds.height());
        let scale = (f64::from(width) / size.0).min(f64::from(height) / size.1);
        // The middle of each column, and a bit below that of the picture: above it are the
        // browser's own bars.
        let down = y + (size.1 * scale * 0.1) as i32;
        let across = |at: i32| x + (size.0 * scale * f64::from(2 * at - 3) / 8.) as i32;
        let now: Vec<u32> = (0..4)
            .map(|at| phone.pixel(across(at), down))
            .collect::<Outcome<_>>()?;
        let green = |color: u32| color.to_be_bytes()[2];
        let is_still = now == last && green(now[0]) < 100 && green(now[1]) > 150;
        last.clone_from(&now);
        Ok(is_still.then_some(now))
    });
    seen.map_err(|error| format!("the last ones were {last:06x?}: {error}"))
}

/// A tab and a whole screen that somebody shares from a browser. They have the right colors: at
/// most 2 steps off when that was measured. BACKLOG.md, “Colors of a call that aren't BT.601”, has
/// the numbers.
pub fn colors(phone: &Phone) -> Outcome {
    begins(phone)?;
    press_row(phone, HER_ROW)?;
    field(phone, MESSAGE)?;
    press_button(phone, "Call")?;
    allow(phone)?;
    phone.find("Leave call")?;
    for (wish, name) in [("tab", "tab"), ("desktop", "whole screen")] {
        mira(wish)?;
        mira("enter")?;
        sees_her(phone, HER)?;
        let shared = mira("share")?;
        let side = |name: &str| shared[name].as_f64().filter(|side| *side > 0.);
        let size = side("width").zip(side("height"));
        let size = size.ok_or_else(|| format!("nobody knows how large it is: {shared}"))?;
        let seen = four_colors(phone, size)?;
        phone.picture(&format!("shared-{wish}"))?;
        let mut most = 0;
        let each = COLORS.iter().zip(&seen).map(|(sent, seen)| {
            let off = steps(*sent, *seen);
            most = most.max(off);
            format!("{sent:06x} is {seen:06x}, {off} off")
        });
        let each = each.collect::<Vec<_>>().join("; ");
        phone.note(&format!(
            "a {name} that a browser shares, as {}: {each}. It writes it as {}",
            shared["surface"], shared["written"]
        ))?;
        ensure!(most <= CLOSE, "the colors of a {name} are wrong: {each}");
        mira("leave")?;
        phone.until("end of her screen", 20, || {
            Ok((!phone.shows(HER_SCREEN)?).then_some(()))
        })?;
    }
    mira("usual")?;
    mira("enter")?;
    sees_her(phone, HER)?;
    leaves(phone)
}

/// Pictures of the phone's camera come, and they are higher than wide or the other way round.
fn films(now: &Value, is_high: bool) -> bool {
    let side = |name: &str| now[name].as_i64().unwrap_or(0);
    let (width, height) = (side("width"), side("height"));
    now["camera"] == true
        && side("frames") > 0
        && width > 0
        && height > 0
        && (height > width) == is_high
}

/// Waits until the pictures of the camera are turned for a phone that is held like this.
fn until_turned(phone: &Phone, quarters: u64) -> Outcome {
    let mut last = 0;
    let turned = phone.until("a picture for how the phone is held", 20, || {
        last = phone.counters_of(MAIN)?["camera_turn"];
        Ok((last == quarters).then_some(()))
    });
    turned.map_err(|error| format!("the last one was turned for {last}: {error}"))
}

fn is_dark(now: &Value) -> bool {
    now["camera"] == false && now["frames"] == 0
}

/// Whether Android says that this app records the screen.
fn records_screen(phone: &Phone) -> Outcome<bool> {
    Ok(phone.shell("dumpsys media_projection")?.contains(APP))
}

fn until_records(phone: &Phone, wanted: bool) -> Outcome {
    let what = if wanted {
        "recording of the screen"
    } else {
        "end of the recording"
    };
    phone.until(what, 20, || {
        Ok((records_screen(phone)? == wanted).then_some(()))
    })
}

/// Lets others see everything. Since Android 14 the question offers one app first.
fn allow_screen(phone: &Phone) -> Outcome {
    const START: [&str; 4] = ["Start now", "Start", "Share screen", "Next"];
    let mut is_all = false;
    phone.until("answer about the screen", 60, || {
        if phone.shows("Stop sharing")? {
            return Ok(Some(()));
        }
        let nodes = phone.nodes(None)?;
        let find = |wanted: &dyn Fn(&Node) -> bool| {
            let mut others = nodes.iter().filter(|node| node.package != APP);
            others.find(|node| wanted(node))
        };
        let all = find(&|node| node.label().to_lowercase().contains("entire screen"));
        let choice = find(&|node| node.class == "android.widget.Spinner");
        let step = if is_all || (all.is_none() && choice.is_none()) {
            find(&|node| node.enabled && START.contains(&node.label()))
        } else {
            all.or(choice)
        };
        if let Some(step) = step
            && phone.tap(step)?
        {
            is_all |= all.is_some();
            sleep(Duration::from_secs(1));
        }
        Ok(None)
    })
}

/// Theo's screen is seen once Android has asked, also while he is in another app, and nothing is
/// recorded before that or afterwards.
pub fn shares(phone: &Phone) -> Outcome {
    let is_seen = |now: &Value| {
        let side = |name: &str| now[name].as_i64().unwrap_or(0);
        now["shares"] == true && side("frames") > 0 && side("height") > side("width")
    };
    let is_over = |now: &Value| now["shares"] == false && now["frames"] == 0;
    let until = |what: &str, wanted: &dyn Fn(&Value) -> bool| {
        until_wish(phone, "screen", what, wanted).map(drop)
    };
    begins(phone)?;
    press_row(phone, HER_ROW)?;
    field(phone, MESSAGE)?;
    press_button(phone, "Call")?;
    allow(phone)?;
    mira("enter")?;
    sees_her(phone, HER)?;
    until("no screen yet", &is_over)?;
    ensure!(!records_screen(phone)?, "it records before anybody asked");

    press_button(phone, "Share screen")?;
    allow_screen(phone)?;
    until("the phone’s screen", &is_seen)?;
    until_records(phone, true)?;
    phone.picture("shares")?;
    // Showing other apps is what it is for.
    phone.shell("input keyevent KEYCODE_HOME")?;
    sleep(Duration::from_secs(5));
    until("the screen behind another app", &is_seen)?;
    open(phone)?;
    press_button(phone, "Stop sharing")?;
    until("the end of the screen", &is_over)?;
    until_records(phone, false)?;
    until_she(phone, "the sound afterwards", is_heard)?;

    // The call takes it along.
    press_button(phone, "Share screen")?;
    allow_screen(phone)?;
    until("the phone’s screen again", &is_seen)?;
    leaves(phone)?;
    until_records(phone, false)
}

/// Theo's camera goes on after Android's own question, films with either side however the phone is
/// held, and goes off with the app.
pub fn shows(phone: &Phone) -> Outcome {
    begins(phone)?;
    press_row(phone, HER_ROW)?;
    field(phone, MESSAGE)?;
    press_button(phone, "Call")?;
    allow(phone)?;
    mira("enter")?;
    sees_her(phone, HER)?;
    until_she_sees(phone, "no camera yet", is_dark)?;

    press_button(phone, "Turn camera on")?;
    // 1.x was never on this phone, so nobody hid their room there, and the app has nothing to ask
    // itself. Its tests have the other cases. This would wait in vain behind a question of its own.
    phone.until("Android's question about the camera", 15, || {
        let nodes = phone.nodes(None)?;
        let is_there = nodes
            .iter()
            .any(|node| node.label().contains("take pictures"));
        Ok(is_there.then_some(()))
    })?;
    until_she_sees(phone, "no camera before the answer", is_dark)?;
    answer(phone, "camera", true)?;
    phone.find("Turn camera off")?;
    until_she_sees(phone, "the front camera, upright", |now| films(now, true))?;
    phone.picture("films")?;
    phone.rotate(1)?;
    until_she_sees(phone, "the front camera, sideways", |now| films(now, false))?;
    until_turned(phone, 1)?;
    // Straight to the other side. Nothing has another size then, and Android tells no activity.
    phone.rotate(3)?;
    until_turned(phone, 3)?;
    until_she_sees(phone, "the front camera, on its other side", |now| {
        films(now, false)
    })?;
    press_button(phone, "Use the back camera")?;
    phone.find("Use the front camera")?;
    until_she_sees(phone, "the back camera, sideways", |now| films(now, false))?;
    phone.rotate(0)?;
    until_she_sees(phone, "the back camera, upright", |now| films(now, true))?;

    // Nobody looks at the app then, so nobody would know that others see them.
    phone.shell("input keyevent KEYCODE_HOME")?;
    until_she_sees(phone, "the end of the camera", is_dark)?;
    until_she(phone, "the sound without the camera", is_heard)?;
    open(phone)?;
    phone.find_start("Your camera went off because you left the app.")?;
    phone.find("Turn camera on")?;
    until_she_sees(phone, "no camera by itself", is_dark)?;
    leaves(phone)
}

/// Mira calls, and Theo answers on the card that lies over the lists.
pub fn answers(phone: &Phone) -> Outcome {
    begins(phone)?;
    let came = mira("enter")?;
    ensure!(
        came["created"] == true,
        "a call is there that Mira couldn’t end, so nothing rings"
    );
    phone.find("Decline")?;
    phone.picture("call-rings")?;
    press_button(phone, "Answer")?;
    allow(phone)?;
    sees_her(phone, HER)?;
    until_she(phone, "the phone’s sound", is_heard)?;
    until_plays(phone, true)?;
    leaves(phone)
}

/// The notice of a call that rings, as Android has it: its line, and the ID that the app gave it.
fn ring(phone: &Phone) -> Outcome<(String, String)> {
    let found = phone.until("the notice of a call that rings", 20, || {
        let dump = phone.shell("dumpsys notification --noredact")?;
        let mut lines = dump.lines();
        let line = lines.find(|line| {
            line.contains("NotificationRecord(") && line.contains(APP) && line.contains("/ring:")
        });
        Ok(line.and_then(|line| {
            let (_, rest) = line.split_once("tag=")?;
            Some((line.to_owned(), rest.split(' ').next()?.to_owned()))
        }))
    });
    found.map_err(|error| {
        // The app says there why, without names.
        let log = phone
            .shell("logcat -d -v raw -s Aulora:W")
            .unwrap_or_default();
        format!("the app has logged “{}”: {error}", log.trim())
    })
}

/// Presses a button of the ring where Android shows it.
fn press_outside(phone: &Phone, button: &str) -> Outcome {
    const SHADE: &str = "com.android.systemui";
    phone.shell("cmd statusbar expand-notifications")?;
    let is_it = |node: &Node| node.package == SHADE && node.label().eq_ignore_ascii_case(button);
    phone.until(&format!("“{button}” on the notice"), 20, || {
        if phone.act(None, is_it, ACTION_CLICK, None)? == Some(true) {
            return Ok(Some(()));
        }
        let nodes = phone.nodes(Some(SHADE))?;
        let title = nodes.iter().find(|node| node.label().starts_with(HER));
        if let Some(title) = title {
            unfold(phone, title.label())?;
        }
        Ok(None)
    })
}

/// A call has been, and its own quiet notice must not have made the next ring quiet. Another app
/// can open ours with everything that this notice has, but for its secret.
pub fn rings(phone: &Phone) -> Outcome {
    begins(phone)?;
    press_row(phone, HER_ROW)?;
    field(phone, MESSAGE)?;
    press_button(phone, "Call")?;
    allow(phone)?;
    mira("enter")?;
    sees_her(phone, HER)?;
    leaves(phone)?;

    ensure!(
        mira("enter")?["created"] == true,
        "it is still the old call"
    );
    phone.find("Decline")?;
    phone.shell("input keyevent KEYCODE_HOME")?;
    let (line, id) = ring(phone)?;
    ensure!(line.contains("channel=incoming-call"), "it is in {line}");
    let dump = phone.shell("dumpsys notification --noredact")?;
    let channel = dump
        .lines()
        .find(|line| line.contains("NotificationChannel{mId='incoming-call'"))
        .ok_or("Android has no channel for it")?;
    ensure!(
        channel.contains("mImportance=4") && !channel.contains("mSound=null"),
        "it is a quiet one: {channel}"
    );

    // As a web page or any other app can do it.
    let (_, call) = id.rsplit_once("ring:").ok_or("a call without an ID")?;
    let place = json!({ "type": "call", "call": call, "channel": null });
    phone.shell(&format!(
        "am start -W -n {MAIN} --es notice {id} --es place {place} --es answer yes --es secret 0"
    ))?;
    phone.find("Decline")?;
    sleep(Duration::from_secs(4));
    ensure!(!phone.shows("Leave call")?, "a forged notice has answered");
    ensure!(mira("look")?["people"] == 0, "the server has them in it");

    phone.shell("input keyevent KEYCODE_HOME")?;
    ring(phone)?;
    press_outside(phone, "Answer")?;
    sees_her(phone, HER)?;
    until_she(phone, "the phone’s sound", is_heard)?;
    leaves(phone)?;

    // Whoever calls hears that nobody comes, although the app is closed.
    ensure!(
        mira("enter")?["created"] == true,
        "it is still the old call"
    );
    phone.find("Decline")?;
    phone.shell("input keyevent KEYCODE_HOME")?;
    ring(phone)?;
    press_outside(phone, "Decline")?;
    until_wish(phone, "rings", "the end of the ring", |now| {
        now["rings"] == false
    })?;
    phone.shell("cmd statusbar collapse")?;
    mira("leave").map(drop)
}

/// One finger holds the button, another one comes down beside it, and the first one goes.
pub fn talks(phone: &Phone) -> Outcome {
    // Values of `MotionEvent`. The number of the finger that comes or goes stands above them.
    const DOWN: i32 = 0;
    const UP: i32 = 1;
    const MOVE: i32 = 2;
    const POINTER_DOWN: i32 = 5;
    const POINTER_UP: i32 = 6;
    const SECOND: i32 = 1 << 8;
    let is_quiet = |now: &Value| now["people"] == 1 && now["packets"] == 0;
    let talks = |now: &Value| now["packets"].as_i64() > Some(0);
    begins(phone)?;
    press_row(phone, HER_ROW)?;
    field(phone, MESSAGE)?;
    press_button(phone, "Call")?;
    allow(phone)?;
    mira("enter")?;
    sees_her(phone, HER)?;
    press_button(phone, "Sound and people")?;
    let choice = phone.find_start("Push to talk")?;
    phone.press(choice.label())?;
    press_button(phone, "Back")?;
    // A screen reader hears whether they are heard now.
    let button = phone.find("Hold to talk, off")?.bounds.center();
    until_she(phone, "silence while nobody holds the button", is_quiet)?;

    let nodes = phone.app()?;
    let beside = nodes.iter().find(|node| node.label() == "You");
    let beside = beside.ok_or("the list of people is gone")?.bounds.center();
    let began = phone.fingers(None, DOWN, &[(0, button)])?;
    let hold = || -> Outcome {
        until_she(phone, "the phone’s sound", talks)?;
        let both = [(0, button), (1, beside)];
        phone.fingers(Some(began), POINTER_DOWN | SECOND, &both)?;
        until_she(phone, "the sound with a second finger", talks)?;
        // The first one slides away before it goes.
        let both = [(0, (button.0, beside.1)), (1, beside)];
        phone.fingers(Some(began), MOVE, &both)?;
        phone.fingers(Some(began), POINTER_UP, &both)?;
        until_she(phone, "silence once the first finger is gone", is_quiet).map(drop)
    };
    let outcome = hold();
    phone.fingers(Some(began), UP, &[(1, beside)])?;
    outcome?;
    leaves(phone)
}
