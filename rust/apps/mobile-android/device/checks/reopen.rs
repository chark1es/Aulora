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

/// Two activities to compare with, each in a process of its own. Android's own does
/// nothing at all. The other has one plain text field, set up like the app's.
const CONTROLS: [(&str, &str, &str); 2] = [
    (
        "blank",
        "dev.spwnd.aulora.rustspike.device/android.app.Activity",
        "dev.spwnd.aulora.rustspike.device:blank",
    ),
    (
        "text field",
        "dev.spwnd.aulora.rustspike.device/.FieldActivity",
        "dev.spwnd.aulora.rustspike.device:field",
    ),
];

/// The global references that the VM holds for one process.
struct Held {
    /// The VM's own count.
    total: u64,
    classes: BTreeMap<String, u64>,
}

/// Has every process collect its garbage. An object that an activity shared stays
/// referenced here until the process that it was shared with has done so.
fn collect(phone: &Phone) -> Outcome {
    phone.shell("su 0 sh /data/local/tmp/settle.sh")?;
    Ok(())
}

/// Counts after a collection in this process alone.
fn held(phone: &Phone, process: &str) -> Outcome<Held> {
    const DUMP: &str = "/data/local/tmp/aulora.hprof";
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

/// Before, halfway and after opening it 100 times, and after everyone else has
/// collected too. The first two are also from after such a collection, so the last
/// is the one to compare with the first.
type Trial = [Held; 4];

/// Every class whose count changed, the most grown first.
fn changes(all: &Trial) -> String {
    let count = |held: &Held, class: &str| held.classes.get(class).copied().unwrap_or(0);
    let mut rows: Vec<_> = all
        .iter()
        .flat_map(|held| held.classes.keys())
        .map(|class| (class, all.each_ref().map(|held| count(held, class))))
        .filter(|(_, counts)| counts.iter().any(|count| *count != counts[0]))
        .collect();
    rows.sort_by_key(|(class, [first, _, _, last])| {
        (first.cast_signed() - last.cast_signed(), *class)
    });
    rows.dedup();
    let mut out = all.each_ref().map(|held| held.total.to_string()).join("/");
    for (class, counts) in &rows {
        let _ = write!(out, "; {class} {}", counts.map(|n| n.to_string()).join("/"));
    }
    out
}

fn trial(
    phone: &Phone,
    process: &str,
    open: impl Fn(u64) -> Outcome,
    rest: impl Fn() -> Outcome,
) -> Outcome<Trial> {
    // Classes load once, and each keeps a reference.
    for turn in 0..8 {
        open(turn)?;
    }
    rest()?;
    collect(phone)?;
    let before = held(phone, process)?;
    let half = |start: u64| -> Outcome {
        for turn in start..start + HALF {
            open(turn).map_err(|error| format!("time {turn}: {error}"))?;
        }
        rest()
    };
    half(0)?;
    collect(phone)?;
    let halfway = held(phone, process)?;
    half(HALF)?;
    let uncollected = held(phone, process)?;
    collect(phone)?;
    let after = held(phone, process)?;
    Ok([before, halfway, uncollected, after])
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

    // Four counts for each: at 0, 50 and 100 times, and again at 100 once everyone
    // has collected.
    let ours = changes(&app);
    phone.note(&format!("reopened, app: {ours}"))?;
    let mut controls = String::new();
    for (name, component, process) in CONTROLS {
        let open = |_: u64| -> Outcome {
            phone.shell(&format!("am start -W -f 0x10008000 -n {component}"))?;
            Ok(())
        };
        let found = changes(&trial(phone, process, open, || Ok(()))?);
        phone.note(&format!("reopened, {name}: {found}"))?;
        let _ = write!(controls, " With only a {name}: {found}.");
    }
    let [first, _, _, last] = &app;
    ensure!(
        last.total < first.total + MOST,
        "global references grew: {ours}.{controls}"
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
