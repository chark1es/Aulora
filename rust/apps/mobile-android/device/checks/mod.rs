//! One file for each part of the M7 trial, [`server`] and [`boards`] for the app with a real server,
//! and [`call`] for calls, which only a build with LiveKit has.

mod accessibility;
mod audio;
mod boards;
mod call;
mod drive;
mod lifecycle;
mod people;
mod reopen;
mod server;
mod timeline;
mod typing;

use std::{
    thread::sleep,
    time::{Duration, Instant},
};

use jni::{Env, errors::Result, refs::Global, sys::jint};

use crate::{
    android::{Bundle, Instrumentation},
    phone::{APP, Outcome, Phone},
};

type Check = fn(&Phone) -> Outcome;

/// Each starts with a new app. `refuses` is first, because it needs a phone that doesn't
/// know the server's authority yet.
const SERVER: &[(&str, Check)] = &[
    (
        "server: a certificate that isn’t good is refused and explained",
        server::refuses,
    ),
    (
        "server: signing in shows the lists, also after a restart",
        server::signs_in,
    ),
    (
        "server: the lists come back with the network",
        server::reconnects,
    ),
    (
        "server: a message is sent, and a draft survives a restart",
        server::writes,
    ),
    (
        "server: an emoji is found by its name, and said by it",
        server::reacts,
    ),
    (
        "server: a photo is picked, sent without its place, and opened",
        server::sends_a_photo,
    ),
    (
        "server: a title keeps its place with the largest text",
        server::keeps_the_title,
    ),
    (
        "server: a note is written, marked and read",
        server::writes_a_note,
    ),
    (
        "server: a letter takes no longer in a long note",
        server::types_in_a_long_note,
    ),
    (
        "server: a server without calls says so",
        server::explains_calls,
    ),
    (
        "boards: a card is made, moved, and found with a swipe",
        boards::makes_and_moves,
    ),
    (
        "boards: someone decides between two titles",
        boards::two_write,
    ),
    (
        "boards: a lost board goes, and the words for it stay",
        boards::loses_it,
    ),
    (
        "drive: a table is found by its name, and read",
        drive::finds_and_reads,
    ),
    (
        "drive: others get a photo without its place, after an answer",
        drive::adds_a_photo,
    ),
    (
        "drive: a file gets a name, opens offline, and comes back",
        drive::manages,
    ),
    ("server: signing out leaves nothing", server::signs_out),
    (
        "people: a private note is saved, and a draft survives a restart",
        people::notes,
    ),
    (
        "people: a conversation is started with someone",
        people::starts,
    ),
    (
        "channels: one is hidden by a long press, and comes back",
        people::hides,
    ),
    (
        "channels: a private one is made, and nobody else sees it",
        people::makes_a_channel,
    ),
    ("server: someone joins with an invite", server::joins),
];

/// With LiveKit and someone on the other side.
const CALL: &[(&str, Check)] = &[
    (
        "call: two people hear each other, also in the background",
        call::calls,
    ),
    (
        "call: the other one’s camera is on the screen, and in a small window",
        call::sees,
    ),
    (
        "call: the phone’s own camera is seen, and goes off with the app",
        call::shows,
    ),
    (
        "call: the phone’s own screen is seen, also behind other apps",
        call::shares,
    ),
    ("call: one that comes in is answered", call::answers),
    // Last, because it takes the longest and only measures.
    (
        "call: a screen that a browser shares is on the phone",
        call::colors,
    ),
];

const TRIAL: &[(&str, Check)] = &[
    (
        "timeline: rows are recycled and differ in height",
        timeline::recycles,
    ),
    (
        "timeline: older messages arrive without moving the page",
        timeline::prepends,
    ),
    (
        "timeline: focus returns to a recycled row",
        timeline::keeps_focus,
    ),
    (
        "timeline: focus returns to a button in a recycled row",
        timeline::keeps_focus_in_a_row,
    ),
    (
        "timeline: rotation keeps the place in a tall message",
        timeline::keeps_the_place_in_a_tall_row,
    ),
    (
        "typing: Japanese is composed and sent once",
        typing::japanese,
    ),
    (
        "typing: a late keyboard can’t repeat a sent message",
        typing::late,
    ),
    (
        "typing: a paste that is too long is kept and explained",
        typing::too_long,
    ),
    (
        "typing: rotation keeps the cursor and the keyboard",
        typing::cursor,
    ),
    (
        "typing: emoji and right-to-left text are sent once",
        typing::emoji_and_rtl,
    ),
    (
        "typing: the keyboard never covers the message field",
        typing::insets,
    ),
    (
        "typing: a keyboard that claims the whole screen leaves room",
        typing::absurd_inset,
    ),
    (
        "accessibility: every control, normal text",
        accessibility::normal,
    ),
    (
        "accessibility: every control, largest text",
        accessibility::largest,
    ),
    (
        "lifecycle: rotation keeps the draft, reply and place",
        lifecycle::rotation,
    ),
    (
        "lifecycle: a new process restores the draft, reply and edit",
        lifecycle::process,
    ),
    ("lifecycle: the theme follows the system", lifecycle::theme),
    (
        "lifecycle: Back can be previewed, cancelled and finished",
        lifecycle::back,
    ),
    ("audio: refusing the microphone is explained", audio::denied),
    ("audio: refused notifications don’t stop it", audio::hidden),
    (
        "audio: records, plays, pauses for others, and stops",
        audio::runs,
    ),
    ("audio: another app can take over", audio::taken_over),
    (
        "reopen: one reference kept each time is noticed",
        reopen::notices,
    ),
    (
        "reopen: 100 times without a leak or a late callback",
        reopen::hundred,
    ),
];

/// Fails the check, with what was expected.
macro_rules! ensure {
    ($condition:expr, $($message:tt)+) => {{
        // By itself, because a comparison with something that isn't a number doesn't hold either,
        // and Clippy doesn't want that to depend on a `!` before it.
        let holds: bool = $condition;
        if !holds {
            return Err(format!($($message)+));
        }
    }};
}
use ensure;

pub fn run(
    env: &mut Env,
    instrumentation: Global<Instrumentation<'static>>,
    suite: &str,
) -> Result<()> {
    let checks = match suite {
        "server" => SERVER,
        "call" => CALL,
        "trial" => TRIAL,
        // Nothing to run counts as a failure below.
        _ => &[],
    };
    let phone = Phone::new(env, &instrumentation)?;
    let mut failed = 0;
    for (name, check) in checks {
        let start = Instant::now();
        let outcome = check(&phone);
        let seconds = start.elapsed().as_secs();
        let line = match outcome {
            Ok(()) => format!("PASS {name} ({seconds} s)\n"),
            Err(error) => {
                failed += 1;
                let file = format!("/data/local/tmp/aulora-failure-{failed}.png");
                let _ = phone.shell(&format!("screencap -p {file}"));
                if suite != "trial" {
                    // A question of Android's can lie over the app. Then Android takes a second to
                    // clear it away, and ends whatever process the app has by that time, which
                    // would be the next check's.
                    let _ = phone.shell(&format!("pm clear {APP}"));
                    sleep(Duration::from_secs(3));
                }
                format!("FAIL {name} ({seconds} s): {error}\n")
            }
        };
        tell(env, &instrumentation, &line)?;
        // Whatever a check changed must not reach the next one.
        for command in [
            "settings put system font_scale 1.0",
            "cmd statusbar collapse",
        ] {
            let _ = phone.shell(command);
        }
        let _ = phone.night("no");
        if suite == "call" {
            // One that failed can have left the phone turned.
            let _ = phone.rotate(0);
        }
        if suite == "trial" {
            let _ = phone.reopen("").and_then(|()| phone.rotate(0));
        }
    }
    let results = Bundle::new(env)?;
    let key = env.new_string("stream")?;
    let total = checks.len();
    let passed = failed == 0 && total > 0;
    let summary = env.new_string(if passed {
        format!("\nALL {total} DEVICE CHECKS PASSED\n")
    } else {
        format!("\n{failed} OF {total} DEVICE CHECKS FAILED, of the suite “{suite}”\n")
    })?;
    results.put_string(env, &key, &summary)?;
    instrumentation.finish(env, if passed { -1 } else { 0 }, &results)
}

/// Prints right away, so that a hang shows where it is.
fn tell(env: &mut Env, instrumentation: &Instrumentation, line: &str) -> Result<()> {
    const IN_PROGRESS: jint = 1;
    env.with_local_frame(8, |env| {
        let results = Bundle::new(env)?;
        let key = env.new_string("stream")?;
        let line = env.new_string(line)?;
        results.put_string(env, &key, &line)?;
        instrumentation.send_status(env, IN_PROGRESS, &results)
    })
}
