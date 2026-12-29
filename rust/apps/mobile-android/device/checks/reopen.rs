//! Opens the app 100 times in one process, and counts what is left. The README says
//! why it counts the way it does.

use std::{collections::BTreeMap, fmt::Write, thread::sleep, time::Duration};

use super::{audio, ensure};
use crate::{
    android::since,
    heap,
    phone::{APP, Outcome, Phone},
};

/// Loads what Android and the app load only once.
const WARM_UP: u64 = 50;
const TIMES: u64 = 100;
/// Android's own few come and go. One reference leaked each time would be 100.
const MOST: u64 = 10;
/// So often the end is counted again if there are too many. Another process can take a while until
/// it lets go of an object, and then the reference goes. One that is leaked never does.
const AGAIN: usize = 3;

/// The JNI global references that a process holds, by the class of what they refer to.
type Held = BTreeMap<String, u64>;

/// Counts them once every process has collected its garbage. An object that an
/// activity shared stays referenced until the process it was shared with does so.
fn held(phone: &Phone, process: &str) -> Outcome<Held> {
    const DUMP: &str = "/data/local/tmp/aulora.hprof";
    phone.shell("su 0 sh /data/local/tmp/settle.sh")?;
    let pid = phone.pid(process)?;
    let pid = pid.ok_or_else(|| format!("{process} isn’t running"))?;
    let answer = phone.shell(&format!("am dumpheap -g {pid} {DUMP}"))?;
    // Not every version waits until all of it is written.
    let mut size = 0;
    phone.until("whole heap dump", 60, || {
        let now = phone.shell(&format!("stat -c %s {DUMP}"))?;
        let now = now.trim().parse().unwrap_or(0);
        let last = std::mem::replace(&mut size, now);
        sleep(Duration::from_millis(300));
        Ok((now > 0 && now == last).then_some(()))
    })?;
    let dump = phone.shell_bytes(&format!("cat {DUMP}"))?;
    phone.shell(&format!("rm -f {DUMP}"))?;
    let held = heap::global_references(&dump).ok_or_else(|| {
        format!(
            "unreadable heap dump of {} bytes. Android said: {answer}",
            dump.len()
        )
    })?;
    // Every class that Rust uses is one, so none at all means that they were missed.
    ensure!(!held.is_empty(), "the heap dump lists no global reference");
    Ok(held)
}

fn count(held: &Held, class: &str) -> u64 {
    held.get(class).copied().unwrap_or(0)
}

fn total(held: &Held) -> u64 {
    held.values().sum()
}

/// The totals, and every class whose count changed.
fn compare(before: &Held, after: &Held) -> String {
    let mut out = format!("{} → {}", total(before), total(after));
    let mut classes: Vec<_> = before.keys().chain(after.keys()).collect();
    classes.sort();
    classes.dedup();
    for class in classes {
        let (from, to) = (count(before, class), count(after, class));
        if from != to {
            let _ = write!(out, "; {class} {from} → {to}");
        }
    }
    out
}

/// What is left of an activity that was opened many times.
struct Left {
    before: Held,
    /// The lowest count at the end.
    after: Held,
    /// There are too many in all, also in the last count.
    grew: bool,
    /// The first count at the end has more of our own classes, whichever crate they come from.
    /// These have no excuse at all.
    own: bool,
    /// Every count at the end, in words.
    changes: String,
}

/// Opens an activity `times` times, and counts what that leaves behind: after a warm-up, and again
/// at the end.
fn leaves(
    phone: &Phone,
    process: &str,
    (warm_up, times): (u64, u64),
    open: impl Fn(u64) -> Outcome,
    rest: impl Fn() -> Outcome,
) -> Outcome<Left> {
    let open_all = |turns: u64| -> Outcome {
        for turn in 0..turns {
            open(turn).map_err(|error| format!("time {turn}: {error}"))?;
        }
        rest()
    };
    open_all(warm_up)?;
    // The lower one. What only goes a little later would hide as many that are leaked.
    let (one, other) = (held(phone, process)?, held(phone, process)?);
    let before = if total(&other) < total(&one) {
        other
    } else {
        one
    };
    open_all(times)?;
    let mut after = held(phone, process)?;
    let own = after
        .iter()
        .any(|(class, &now)| class.starts_with("dev.spwnd.") && now > count(&before, class));
    let mut changes = compare(&before, &after);
    let grew = |after: &Held| total(after) >= total(&before) + MOST;
    for _ in 0..AGAIN {
        if !grew(&after) {
            break;
        }
        let again = held(phone, process)?;
        let _ = write!(changes, ". Counted again: {}", compare(&before, &again));
        if total(&again) < total(&after) {
            after = again;
        }
    }
    let grew = grew(&after);
    Ok(Left {
        before,
        after,
        grew,
        own,
        changes,
    })
}

fn cycle(phone: &Phone, turn: u64) -> Outcome {
    phone.reopen("")?;
    phone.open_conversation("#general")?;
    // Different things are open when the activity ends.
    match turn % 5 {
        0 => phone.set_text("Message", "draft"),
        1 => {
            let message = phone.find_start("Nina Vale: ")?;
            phone.press(message.label())
        }
        // Audio starts in one activity, runs while that ends, and stops in another.
        2 => {
            phone.press("Back")?;
            phone.press("Audio")?;
            phone.press("Start")?;
            phone.until_counter("audio", |now| now == audio::LIVE)?;
            Ok(())
        }
        3 => {
            phone.press("Back")?;
            phone.press("Audio")?;
            phone.press("Stop")?;
            audio::off(phone)
        }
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
    phone.shell(&format!("pm grant {APP} android.permission.RECORD_AUDIO"))?;
    if since(33) {
        phone.shell(&format!(
            "pm grant {APP} android.permission.POST_NOTIFICATIONS"
        ))?;
    }
    let pid = phone.pid(APP)?.ok_or("the app isn’t running")?;
    let sessions = phone.counter("sessions")?;
    let left = leaves(
        phone,
        APP,
        (WARM_UP, TIMES),
        |turn| cycle(phone, turn),
        || phone.reopen(""),
    )?;
    let changes = left.changes;
    phone.note(&format!("reopened {TIMES} times, references {changes}"))?;

    ensure!(phone.pid(APP)? == Some(pid), "the process ended on the way");
    let counters = phone.counters()?;
    // And once more before each count.
    let opened = counters["sessions"] - sessions;
    ensure!(opened == WARM_UP + TIMES + 2, "it opened {opened} times");
    ensure!(
        counters["live"] == 1 && counters["screens"] == 1,
        "sessions or screens are left: {counters:?}"
    );
    ensure!(
        counters["late"] == 0,
        "{} callbacks came after their screen ended",
        counters["late"]
    );
    // `closing` came while a screen was being taken down, which is when Android tells a
    // list that its rows go. They do nothing, so they are only written down.
    phone.note(&format!(
        "callbacks while closing {}, late ones of the audio service {}",
        counters["closing"], counters["audio_late"]
    ))?;
    ensure!(
        counters["audio_late"] == 0,
        "{} callbacks of the audio service came after it ended",
        counters["audio_late"]
    );
    // An activity can take a second collection to go.
    let mut there = 0;
    let gone = phone.until("collected activities", 20, || {
        there = activities(phone)?;
        Ok((there == 1).then_some(()))
    });
    gone.map_err(|_| format!("{there} activities are still in memory"))?;
    ensure!(!left.own, "more of our own classes are held: {changes}");
    ensure!(!left.grew, "global references grew: {changes}");
    Ok(())
}

/// The same count, of an activity in the tests' own APK that keeps one reference each
/// time it opens. If this went unnoticed, the check above would mean nothing. Both signs have to be
/// there, each by itself, and the references also after every further count.
pub fn notices(phone: &Phone) -> Outcome {
    const LEAKY: &str = "dev.spwnd.aulora.device.LeakyActivity";
    const PROCESS: &str = "dev.spwnd.aulora.device:leaky";
    const KEPT: u64 = 20;
    let open = |_: u64| -> Outcome {
        let component = "dev.spwnd.aulora.device/.LeakyActivity";
        phone.shell(&format!("am start -W -f 0x10008000 -n {component}"))?;
        Ok(())
    };
    let left = leaves(phone, PROCESS, (5, KEPT), open, || Ok(()))?;
    let changes = &left.changes;
    phone.note(&format!("kept {KEPT} on purpose, references {changes}"))?;
    let found = count(&left.after, LEAKY) - count(&left.before, LEAKY);
    ensure!(
        left.grew && left.own && found == KEPT,
        "it kept {KEPT} references, and {found} were found: {changes}"
    );
    Ok(())
}
