//! One file for each part of the M7 trial.

mod accessibility;
mod audio;
mod lifecycle;
mod reopen;
mod timeline;
mod typing;

use std::time::Instant;

use jni::{Env, errors::Result, refs::Global, sys::jint};

use crate::{
    android::{Bundle, Instrumentation},
    phone::{Outcome, Phone},
};

type Check = fn(&Phone) -> Outcome;

const CHECKS: &[(&str, Check)] = &[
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
    ($condition:expr, $($message:tt)+) => {
        if !$condition {
            return Err(format!($($message)+));
        }
    };
}
use ensure;

pub fn run(env: &mut Env, instrumentation: Global<Instrumentation<'static>>) -> Result<()> {
    let phone = Phone::new(env, &instrumentation)?;
    let mut failed = 0;
    for (name, check) in CHECKS {
        let start = Instant::now();
        let outcome = check(&phone);
        let seconds = start.elapsed().as_secs();
        let line = match outcome {
            Ok(()) => format!("PASS {name} ({seconds} s)\n"),
            Err(error) => {
                failed += 1;
                let file = format!("/data/local/tmp/aulora-failure-{failed}.png");
                let _ = phone.shell(&format!("screencap -p {file}"));
                format!("FAIL {name} ({seconds} s): {error}\n")
            }
        };
        tell(env, &instrumentation, &line)?;
        // Whatever a check changed must not reach the next one.
        for command in [
            "settings put system font_scale 1.0",
            "cmd uimode night no",
            "cmd statusbar collapse",
        ] {
            let _ = phone.shell(command);
        }
        let _ = phone.reopen("").and_then(|()| phone.rotate(0));
    }
    let results = Bundle::new(env)?;
    let key = env.new_string("stream")?;
    let total = CHECKS.len();
    let summary = env.new_string(if failed == 0 {
        format!("\nALL {total} DEVICE CHECKS PASSED\n")
    } else {
        format!("\n{failed} OF {total} DEVICE CHECKS FAILED\n")
    })?;
    results.put_string(env, &key, &summary)?;
    instrumentation.finish(env, if failed == 0 { -1 } else { 0 }, &results)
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
