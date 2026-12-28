//! Text from a keyboard that composes, through Android's input connection.

use std::{thread::sleep, time::Duration};

use super::ensure;
use crate::phone::{Bounds, Node, Outcome, Phone, Typist};

const ME: &str = "Eli Rowan";

fn open(phone: &Phone) -> Outcome<Typist> {
    phone.use_scripted_keyboard()?;
    phone.fresh("")?;
    phone.open_conversation("#general")?;
    phone.touch("Message")?;
    phone.connect()
}

fn field(phone: &Phone) -> Outcome<Node> {
    phone.until("message field", 10, || {
        Ok(phone.app()?.into_iter().find(|node| node.hint == "Message"))
    })
}

fn holds(phone: &Phone, wanted: &str) -> Outcome {
    let mut last = String::new();
    let found = phone.until("text in the field", 5, || {
        last = field(phone)?.text;
        Ok((last == wanted).then_some(()))
    });
    found.map_err(|_| format!("the field holds “{last}”, not “{wanted}”"))
}

/// Looks for a while, because what a late keyboard does takes its time.
fn stays_empty(phone: &Phone) -> Outcome {
    for _ in 0..8 {
        let text = field(phone)?.text;
        ensure!(text.is_empty(), "“{text}” came back into the field");
        sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// Sends, and checks that exactly one message holds exactly `body`.
fn sends(phone: &Phone, body: &str) -> Outcome {
    let rows = adds(phone)?;
    is_there_once(phone, body, rows)
}

/// Sends what is in the field, and says how many rows there are then.
fn adds(phone: &Phone) -> Outcome<u64> {
    let rows = phone.counter("rows")? + 1;
    phone.press("Send")?;
    phone.until_counter("rows", |now| now == rows)?;
    Ok(rows)
}

fn is_there_once(phone: &Phone, body: &str, rows: u64) -> Outcome {
    let label = format!("{ME}: {body}");
    phone.find(&label)?;
    let count = phone.rows()?.iter().filter(|r| r.label() == label).count();
    ensure!(count == 1, "“{body}” is there {count} times");
    ensure!(phone.counter("rows")? == rows, "more than one was added");
    holds(phone, "")
}

pub fn japanese(phone: &Phone) -> Outcome {
    let keyboard = open(phone)?;
    for step in ["n", "に", "にh", "にほ", "にほん", "日本"] {
        ensure!(keyboard.compose(step)?, "“{step}” was refused");
        holds(phone, step)?;
    }
    ensure!(keyboard.commit("日本語")?, "the commit was refused");
    holds(phone, "日本語")?;
    keyboard.compose("を")?;
    keyboard.compose("をはな")?;
    keyboard.commit("を話す")?;
    let before = keyboard.before_cursor()?;
    ensure!(before == "日本語を話す", "the keyboard reads “{before}”");
    sends(phone, "日本語を話す")
}

pub fn late(phone: &Phone) -> Outcome {
    let keyboard = open(phone)?;
    keyboard.commit("明日 ")?;
    keyboard.compose("かな")?;
    holds(phone, "明日 かな")?;
    // Still composing. What is on the screen is what is sent.
    sends(phone, "明日 かな")?;
    let rows = phone.counter("rows")?;
    // A keyboard that hasn't noticed yet finishes its word through the connection
    // that it had, in every way that it can. Nothing of it may come back.
    for (what, result) in [
        ("finish", keyboard.finish()),
        ("commit", keyboard.commit("仮名")),
        ("compose", keyboard.compose("かなで")),
    ] {
        // Whether Android refuses it is its own business.
        result.map_err(|error| format!("late {what}: {error}"))?;
        stays_empty(phone).map_err(|error| format!("late {what}: {error}"))?;
    }
    ensure!(phone.counter("rows")? == rows, "the message was sent again");
    let keyboard = phone.connect()?;
    keyboard.finish()?;
    holds(phone, "")?;
    ensure!(phone.counter("rows")? == rows, "the message was sent again");
    keyboard.compose("次")?;
    keyboard.commit("次")?;
    sends(phone, "次")
}

/// Where the field and "Send" are, once both stand still. The keyboard can still be on its way,
/// and lifts both at once: whoever looks at one after the other finds them far apart.
fn field_and_send(phone: &Phone) -> Outcome<(Bounds, Bounds)> {
    let mut last = None;
    phone.until("message field and “Send” that stand still", 10, || {
        let nodes = phone.app()?;
        let field = nodes.iter().find(|node| node.hint == "Message");
        let send = nodes.iter().find(|node| node.label() == "Send");
        let now = field
            .zip(send)
            .map(|(field, send)| (field.bounds, send.bounds));
        let is_still = now == last;
        last = now;
        Ok(now.filter(|_| is_still))
    })
}

/// A paste that is too long stays as it is, is explained, and can't be sent.
pub fn too_long(phone: &Phone) -> Outcome {
    let keyboard = open(phone)?;
    let rows = phone.counter("rows")?;
    let long = "x".repeat(4012);
    keyboard.commit(&long)?;
    phone.find("12 characters too long to send")?;
    // Beside the end of a field with many lines, and all of it.
    let (text, send) = field_and_send(phone)?;
    let least = (48. * phone.density()?).floor() as i32;
    ensure!(
        (send.bottom - text.bottom).abs() <= 1 && send.height() >= least,
        "Send is at {send:?}, beside the field at {text:?}"
    );
    phone.press("Send")?;
    let text = field(phone)?.text;
    ensure!(
        text.len() == 4012 && phone.counter("rows")? == rows,
        "{} characters are left, and {} messages were added",
        text.len(),
        phone.counter("rows")? - rows
    );
    // The note goes with its reason.
    phone.set_text("Message", &long[..4000])?;
    phone.until("end of the note", 10, || {
        Ok((!phone.shows("12 characters too long to send")?).then_some(()))
    })?;
    sends(phone, &long[..4000])
}

/// A rotation while someone types keeps the focus, the cursor and the keyboard.
pub fn cursor(phone: &Phone) -> Outcome {
    let keyboard = open(phone)?;
    keyboard.commit("one three")?;
    holds(phone, "one three")?;
    ensure!(keyboard.select(4, 4)?, "the cursor didn’t move");
    // Android only passes that on. The app's answer to this shows that it has done it.
    let before = keyboard.before_cursor()?;
    ensure!(
        before == "one ",
        "the cursor is after “{before}” before the rotation"
    );
    phone.rotate(1)?;
    phone.open_keyboard(window(phone)?)?;
    // Without a touch in between. The words go where the cursor was.
    let keyboard = phone.connect()?;
    let before = keyboard.before_cursor()?;
    ensure!(
        before == "one ",
        "the cursor is after “{before}” once it has turned, and the app put it at {}",
        phone.counter("caret")?
    );
    keyboard.commit("two ")?;
    holds(phone, "one two three")?;
    phone.rotate(0)?;
    holds(phone, "one two three")
}

pub fn emoji_and_rtl(phone: &Phone) -> Outcome {
    let keyboard = open(phone)?;
    let emoji = "👩🏽‍💻🇯🇵❤️";
    keyboard.commit(emoji)?;
    holds(phone, emoji)?;
    sends(phone, emoji)?;

    let keyboard = phone.connect()?;
    keyboard.compose("مرح")?;
    keyboard.commit("مرحبا")?;
    keyboard.commit(" بالعالم")?;
    holds(phone, "مرحبا بالعالم")?;
    // Correcting an earlier word replaces it, and only it.
    ensure!(keyboard.recompose(0, 5)?, "the correction was refused");
    keyboard.compose("أهلا")?;
    keyboard.finish()?;
    holds(phone, "أهلا بالعالم")?;
    sends(phone, "أهلا بالعالم")
}

pub fn insets(phone: &Phone) -> Outcome {
    phone.use_scripted_keyboard()?;
    phone.fresh("")?;
    phone.open_conversation("#general")?;
    for (turns, name) in [(0, "portrait"), (1, "landscape"), (0, "portrait-again")] {
        phone.rotate(turns)?;
        phone.touch("Message")?;
        let window = window(phone)?;
        let keyboard = phone.open_keyboard(window)?;
        ensure!(
            keyboard.height() * 5 < window.height() * 4 && keyboard.bottom <= window.bottom,
            "{name}: the test’s own keyboard is at {keyboard:?} in {window:?}"
        );
        let mut last = None;
        let above = phone.until("message field above the keyboard", 10, || {
            let (send, field) = (phone.find("Send")?.bounds, field(phone)?.bounds);
            last = Some((send, field));
            let clear = send.bottom <= keyboard.top && field.bottom <= keyboard.top;
            Ok(clear.then_some(send))
        });
        phone.picture(&format!("keyboard-{name}"))?;
        let above = above.map_err(|error| {
            format!("{name}: {last:?} under the keyboard at {keyboard:?}: {error}")
        })?;
        // The newest message moved up with it.
        let rows = phone.settled()?;
        let newest = rows.last().ok_or("no rows")?;
        ensure!(
            newest.label().starts_with("Mira Solen: ") && newest.bounds.bottom <= above.top,
            "{name}: the newest message isn’t in view: “{}”",
            newest.label()
        );
        // Closes the keyboard, and nothing else.
        phone.shell("input keyevent KEYCODE_BACK")?;
        phone.until("message field back at the bottom", 10, || {
            Ok((phone.find("Send")?.bounds.bottom > above.bottom).then_some(()))
        })?;
    }
    Ok(())
}

/// The app's whole window, which starts at its first node.
fn window(phone: &Phone) -> Outcome<Bounds> {
    // Right after a rotation, Android has taken the old window away and not shown the new one.
    phone.until("the app’s window", 10, || {
        Ok(phone.app()?.first().map(|root| root.bounds))
    })
}

/// A keyboard that claims the whole screen must not leave the app without any.
pub fn absurd_inset(phone: &Phone) -> Outcome {
    phone.use_absurd_keyboard()?;
    phone.fresh("")?;
    phone.open_conversation("#general")?;
    let window = window(phone)?;
    // Starts a reply, which takes the most room.
    let message = phone.find_start("Mira Solen: ")?;
    phone.press(message.label())?;
    let keyboard = phone.connect()?;
    let least = (48. * phone.density()?).floor() as i32;
    let mut last = Vec::new();
    // The field moves to the top half only if the app was told of the whole claim.
    let moved = phone.until("message field in what is left", 10, || {
        let nodes = phone.app()?;
        last = ["Cancel reply", "Message", "Send"]
            .iter()
            .filter_map(|label| nodes.iter().find(|node| node.label() == *label))
            .map(|node| node.bounds)
            .collect();
        let fits = |bounds: &Bounds| {
            bounds.height() >= least
                && window.contains(*bounds)
                && bounds.bottom * 2 < window.bottom
        };
        Ok((last.len() == 3 && last.iter().all(fits)).then_some(()))
    });
    phone.picture("keyboard-absurd")?;
    moved.map_err(|error| {
        format!("Cancel reply, Message and Send are at {last:?} in {window:?}: {error}")
    })?;
    // And it still works.
    phone.press("Cancel reply")?;
    keyboard.commit("まだ書ける")?;
    let rows = adds(phone)?;
    // The title made room, and comes back when the keyboard goes. So do the messages, of
    // which Android 10 has no room for any.
    phone.shell("input keyevent KEYCODE_BACK")?;
    phone.find("Back")?;
    is_there_once(phone, "まだ書ける", rows)
}
