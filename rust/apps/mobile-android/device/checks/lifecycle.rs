//! Rotation, process death, themes and predictive back.

use std::{thread::sleep, time::Duration};

use super::ensure;
use crate::{
    android::since,
    phone::{APP, Outcome, Phone},
};

fn draft(phone: &Phone, hint: &str) -> Outcome<Option<String>> {
    let nodes = phone.app()?;
    let field = nodes.iter().find(|node| node.hint == hint);
    Ok(field.map(|node| node.text.clone()))
}

fn until_draft(phone: &Phone, hint: &str, wanted: &str) -> Outcome {
    let mut last = None;
    let found = phone.until("text in the field", 15, || {
        last = draft(phone, hint)?;
        Ok((last.as_deref() == Some(wanted)).then_some(()))
    });
    found.map_err(|_| format!("“{hint}” holds {last:?}, not “{wanted}”"))
}

pub fn rotation(phone: &Phone) -> Outcome {
    phone.use_scripted_keyboard()?;
    phone.fresh("--ei archive 10000")?;
    phone.open_conversation("#design-review")?;
    phone.set_text("Message", "  مرحبا 👩🏽‍💻")?;
    phone.scroll_to(5000)?;
    let rows = phone.settled()?;
    let message = rows.get(1).ok_or("no rows")?.label().to_owned();
    phone.press(&message)?;
    phone.find("Cancel reply")?;
    let number = message.split(' ').find(|word| word.starts_with('#'));
    let number = number.ok_or("the message has no number")?;
    let shows_reply = || -> Outcome<bool> {
        Ok(phone
            .app()?
            .iter()
            .any(|node| node.label().starts_with("Replying to ") && node.label().contains(number)))
    };
    let until_reply = || {
        let found = phone.until("reply", 10, || Ok(shows_reply()?.then_some(())));
        found.map_err(|error| format!("the reply isn’t to {number}: {error}"))
    };
    until_reply()?;
    let sessions = phone.counter("sessions")?;
    for (count, turns) in [1, 0, 3, 0].into_iter().enumerate() {
        phone.rotate(turns)?;
        until_draft(phone, "Message", "  مرحبا 👩🏽‍💻")?;
        until_reply().map_err(|error| format!("turn {turns}: {error}"))?;
        // The message that the reply is to stays in view, however short the list.
        let mut shown = Vec::new();
        let found = phone.until("message being replied to", 10, || {
            let rows = phone.settled()?;
            shown = rows.iter().map(|row| row.label().to_owned()).collect();
            Ok(shown.contains(&message).then_some(()))
        });
        found.map_err(|_| format!("turn {turns} lost the place. In view: {shown:?}"))?;
        // Android really did build another activity, and only one is left.
        let counters = phone.counters()?;
        ensure!(
            counters["sessions"] == sessions + count as u64 + 1 && counters["live"] == 1,
            "turn {turns}: {counters:?}"
        );
    }
    Ok(())
}

/// Ends the process as Android does when it needs memory.
fn end_process(phone: &Phone) -> Outcome {
    let old = phone.pid(APP)?.ok_or("the app isn’t running")?;
    phone.shell("input keyevent KEYCODE_HOME")?;
    phone.until("end of the process", 40, || {
        phone.shell(&format!("am kill {APP}"))?;
        sleep(Duration::from_millis(400));
        Ok((phone.pid(APP)? != Some(old)).then_some(()))
    })
}

pub fn process(phone: &Phone) -> Outcome {
    phone.use_scripted_keyboard()?;
    phone.fresh("")?;
    phone.open_conversation("#general")?;
    let original = phone.find_start("Nina Vale: ")?;
    phone.press(original.label())?;
    phone.find("Cancel reply")?;
    phone.set_text("Message", "日本語 draft")?;
    end_process(phone)?;
    phone.launch()?;
    until_draft(phone, "Message", "日本語 draft")?;
    phone.find_start("Replying to Nina Vale")?;

    // An edit comes back too, with the draft and the reply still behind it.
    phone.press("Send")?;
    phone.press("Edit message")?;
    phone.set_text("Edit message", "unfinished")?;
    end_process(phone)?;
    phone.launch()?;
    until_draft(phone, "Edit message", "unfinished")?;
    phone.press("Save")?;
    phone.find("Eli Rowan: unfinished")?;
    let counters = phone.counters()?;
    ensure!(
        counters["sessions"] == 1 && counters["live"] == 1,
        "it wasn’t a new process: {counters:?}"
    );
    // A crash gives no warning, so what was saved or sent has to be in the file
    // already. Each is lost if the app waits until it is paused.
    let crash = || {
        phone.shell(&format!("am force-stop {APP}"))?;
        phone.reopen("")?;
        phone.open_conversation("#general")
    };
    crash()?;
    phone.find("Eli Rowan: unfinished")?;
    phone.set_text("Message", "sent")?;
    phone.press("Send")?;
    phone.find("Eli Rowan: sent")?;
    crash()?;
    phone.find("Eli Rowan: sent")?;
    Ok(())
}

pub fn theme(phone: &Phone) -> Outcome {
    // `bg` in aulora-tokens, light and dark.
    const LIGHT: u32 = 0x00ef_ece6;
    const DARK: u32 = 0x0017_181a;
    phone.shell("cmd uimode night no")?;
    phone.fresh("")?;
    phone.set_text("Search", "general")?;
    for (night, wanted) in [("yes", DARK), ("no", LIGHT), ("yes", DARK)] {
        let sessions = phone.counter("sessions")?;
        phone.shell(&format!("cmd uimode night {night}"))?;
        phone.until_counter("sessions", |now| now > sessions)?;
        until_draft(phone, "Search", "general")?;
        // Left of the list, where nothing is drawn over the background.
        let list = phone.list()?.bounds;
        let mut last = 0;
        let found = phone.until("theme", 10, || {
            last = phone.pixel(list.left + 2, list.bottom - 40)?;
            Ok((last == wanted).then_some(()))
        });
        found.map_err(|_| format!("night {night}: {last:#08x}, not {wanted:#08x}"))?;
    }
    Ok(())
}

/// A finger from the left edge. It ends where the last of `path` says.
fn swipe(phone: &Phone, path: &[i32]) -> Outcome {
    let y = 900;
    phone.shell(&format!("input motionevent DOWN {} {y}", path[0]))?;
    for x in path {
        phone.shell(&format!("input motionevent MOVE {x} {y}"))?;
    }
    phone.shell(&format!(
        "input motionevent UP {} {y}",
        path[path.len() - 1]
    ))?;
    Ok(())
}

pub fn back(phone: &Phone) -> Outcome {
    phone.fresh("")?;
    phone.open_conversation("#general")?;
    // Android 14 is the first that reports the gesture while it is under way.
    let reports = since(34);
    // Out and back to the edge, which cancels.
    swipe(phone, &[1, 40, 120, 260, 420, 260, 120, 30, 3])?;
    if reports {
        phone.until_counter("back_cancelled", |count| count == 1)?;
    } else {
        sleep(Duration::from_secs(1));
    }
    let counters = phone.counters()?;
    let reported = (counters["back_started"], counters["back_cancelled"]);
    let expected = if reports { (1, 1) } else { (0, 0) };
    ensure!(
        reported == expected && (counters["back_moved"] >= 1) == reports,
        "the gesture should have been reported: {reports}. {counters:?}"
    );
    ensure!(
        counters["back_taken"] == 0 && phone.shows("Send")?,
        "a cancelled gesture went back"
    );
    let send = phone.find("Send")?.bounds;
    // All the way, which goes back once.
    swipe(phone, &[1, 40, 120, 260, 420, 600])?;
    phone.find_start("#general: ")?;
    ensure!(phone.counter("back_taken")? == 1, "Back was taken twice");
    ensure!(!phone.shows("Send")?, "the conversation is still there");
    // The screen is its full size again.
    phone.open_conversation("#general")?;
    let again = phone.find("Send")?.bounds;
    ensure!(again == send, "Send moved from {send:?} to {again:?}");
    phone.press("Back")?;
    phone.find_start("#general: ")?;

    // With nothing to go back to, Android has the gesture and leaves the app.
    let taken = phone.counter("back_taken")?;
    swipe(phone, &[1, 40, 120, 260, 420, 600])?;
    phone.until("home screen", 10, || {
        Ok(phone.app()?.is_empty().then_some(()))
    })?;
    // Android may have ended the activity, which would have reported it. The process and
    // what it counted are still there.
    phone.launch()?;
    let now = phone.counter("back_taken")?;
    ensure!(
        now == taken,
        "Back was taken {taken} times before the directory, and {now} times after it"
    );
    Ok(())
}
