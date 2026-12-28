//! Opens the app 100 times in one process, and counts what is left.

use super::ensure;
use crate::phone::{APP, Outcome, Phone};

const TIMES: u64 = 100;

fn cycle(phone: &Phone, turn: u64) -> Outcome {
    phone.reopen("")?;
    phone.open_conversation("#general")?;
    // Different things are open when the activity ends.
    match turn % 4 {
        0 => phone.set_text("Message", "draft"),
        1 => {
            let message = phone.find_start("Nina Vale: ")?;
            phone.press(message.label())
        }
        2 => phone.press("Back").and_then(|()| phone.press("Audio")),
        _ => Ok(()),
    }
}

/// How many global references the VM holds for the app, from its own stack dump.
fn global_references(phone: &Phone, pid: u32) -> Outcome<u64> {
    let answer = phone.shell(&format!("su 0 sh /data/local/tmp/globals.sh {pid}"))?;
    let count = answer
        .split_once("globals=")
        .and_then(|(_, rest)| rest.split(' ').next()?.trim().parse().ok());
    count.ok_or_else(|| format!("no count of global references in: {answer}"))
}

/// Android collects garbage before it counts these.
fn activities(phone: &Phone) -> Outcome<u64> {
    let memory = phone.shell(&format!("dumpsys meminfo {APP}"))?;
    let mut words = memory.split_whitespace();
    words
        .find(|word| *word == "Activities:")
        .and_then(|_| words.next()?.parse().ok())
        .ok_or_else(|| format!("no activity count in: {memory}"))
}

pub fn hundred(phone: &Phone) -> Outcome {
    phone.use_scripted_keyboard()?;
    phone.fresh("")?;
    // Classes load once, and each keeps a reference.
    for turn in 0..8 {
        cycle(phone, turn)?;
    }
    phone.reopen("")?;
    let pid = phone.pid()?.ok_or("the app isn’t running")?;
    let before = phone.counters()?;
    let references = global_references(phone, pid)?;

    for turn in 0..TIMES {
        cycle(phone, turn).map_err(|error| format!("time {turn}: {error}"))?;
    }
    phone.reopen("")?;

    ensure!(phone.pid()? == Some(pid), "the process ended on the way");
    let after = phone.counters()?;
    let opened = after["sessions"] - before["sessions"];
    ensure!(opened == TIMES + 1, "it opened {opened} times");
    ensure!(
        after["live"] == 1 && after["screens"] == 1,
        "sessions or screens are left: {after:?}"
    );
    ensure!(
        after["late"] == 0,
        "{} callbacks came after their screen ended",
        after["late"]
    );
    // An activity can take a second collection to go.
    let mut left = 0;
    let gone = phone.until("collected activities", 20, || {
        left = activities(phone)?;
        Ok((left == 1).then_some(()))
    });
    gone.map_err(|_| format!("{left} activities are still in memory"))?;
    let now = global_references(phone, pid)?;
    // Android's own few come and go. One leaked each time would be 100.
    ensure!(
        now < references + 10,
        "global references went from {references} to {now}"
    );
    phone.note(&format!(
        "{opened} opened, 1 activity left, global references {references} to {now}, 0 late callbacks"
    ))
}
