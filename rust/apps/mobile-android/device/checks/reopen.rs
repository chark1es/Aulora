//! Opens the app 100 times in one process, and counts what is left.

use std::{collections::BTreeMap, fmt::Write};

use super::ensure;
use crate::{
    heap,
    phone::{APP, Outcome, Phone},
};

const HALF: u64 = 50;
/// One reference leaked each time would be 100. Android's own few come and go.
const MOST: u64 = 10;

/// An activity of Android's own, with no code, in a process of its own. Whatever
/// grows there too is not the app's doing.
const BLANK: &str = "dev.spwnd.aulora.rustspike.device/android.app.Activity";
const BLANK_PROCESS: &str = "dev.spwnd.aulora.rustspike.device:blank";

/// Everyone who may hold on to something that an activity shared: Android itself,
/// what draws around the app, and the keyboard, which is in this process.
const OTHERS: &str = "system_server com.android.systemui com.google.android.apps.nexuslauncher \
                      dev.spwnd.aulora.rustspike.device";

/// The global references that the VM holds for one process.
struct Held {
    /// The VM's own count.
    total: u64,
    classes: BTreeMap<String, u64>,
}

fn held(phone: &Phone, process: &str) -> Outcome<Held> {
    const DUMP: &str = "/data/local/tmp/aulora.hprof";
    phone.shell(&format!(
        "su 0 sh /data/local/tmp/settle.sh {OTHERS} {process}"
    ))?;
    let pid = phone.pid(process)?;
    let pid = pid.ok_or_else(|| format!("{process} isn’t running"))?;
    let answer = phone.shell(&format!("su 0 sh /data/local/tmp/globals.sh {pid}"))?;
    let total = answer
        .split_once("globals=")
        .and_then(|(_, rest)| rest.split(' ').next()?.trim().parse().ok())
        .ok_or_else(|| format!("no count of global references in: {answer}"))?;
    let answer = phone.shell(&format!("am dumpheap -g {pid} {DUMP}"))?;
    let dump = phone.shell_bytes(&format!("cat {DUMP}"))?;
    phone.shell(&format!("rm -f {DUMP}"))?;
    let classes = heap::global_references(&dump).ok_or_else(|| {
        format!(
            "unreadable heap dump of {} bytes. Android said: {answer}",
            dump.len()
        )
    })?;
    Ok(Held { total, classes })
}

/// The classes whose count changed, the most grown first.
fn changes(all: &[Held; 3]) -> String {
    let count = |held: &Held, class: &str| held.classes.get(class).copied().unwrap_or(0);
    let mut rows: Vec<_> = all
        .iter()
        .flat_map(|held| held.classes.keys())
        .map(|class| (class, all.each_ref().map(|held| count(held, class))))
        .filter(|(_, [first, middle, last])| first != middle || middle != last)
        .collect();
    rows.sort_by_key(|(class, [first, _, last])| {
        (first.cast_signed() - last.cast_signed(), *class)
    });
    rows.dedup();
    let mut out = all
        .each_ref()
        .map(|held| held.total.to_string())
        .join(" → ");
    for (class, counts) in rows.iter().take(25) {
        let _ = write!(out, "; {class} {}", counts.map(|n| n.to_string()).join("/"));
    }
    out
}

/// Counts what `process` holds before, halfway and after opening it 100 times.
fn trial(
    phone: &Phone,
    process: &str,
    open: impl Fn(u64) -> Outcome,
    rest: impl Fn() -> Outcome,
) -> Outcome<[Held; 3]> {
    // Classes load once, and each keeps a reference.
    for turn in 0..8 {
        open(turn)?;
    }
    rest()?;
    let before = held(phone, process)?;
    let half = |start: u64| -> Outcome<Held> {
        for turn in start..start + HALF {
            open(turn).map_err(|error| format!("time {turn}: {error}"))?;
        }
        rest()?;
        held(phone, process)
    };
    Ok([before, half(0)?, half(HALF)?])
}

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
    let pid = phone.pid(APP)?.ok_or("the app isn’t running")?;
    let before = phone.counter("sessions")?;
    let app = trial(phone, APP, |turn| cycle(phone, turn), || phone.reopen(""))?;

    ensure!(phone.pid(APP)? == Some(pid), "the process ended on the way");
    let after = phone.counters()?;
    // Eight to warm up, and one more before each count.
    let opened = after["sessions"] - before;
    ensure!(opened == 2 * HALF + 8 + 3, "it opened {opened} times");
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

    let blank = trial(
        phone,
        BLANK_PROCESS,
        |_| {
            phone.shell(&format!("am start -W -f 0x10008000 -n {BLANK}"))?;
            Ok(())
        },
        || Ok(()),
    )?;
    let (ours, control) = (changes(&app), changes(&blank));
    phone.note(&format!("reopened, 1 activity left, 0 late. app: {ours}"))?;
    phone.note(&format!("reopened, blank activity: {control}"))?;
    let [first, _, last] = &app;
    ensure!(
        last.total < first.total + MOST,
        "global references grew: {ours}. In a blank activity: {control}"
    );
    // The app's own classes have no excuse at all.
    for (class, count) in &last.classes {
        let start = first.classes.get(class).copied().unwrap_or(0);
        ensure!(
            !class.starts_with(APP) || *count <= start,
            "{class} went from {start} to {count}: {ours}"
        );
    }
    Ok(())
}
