//! Boards with the real server. Theo may change them until somebody takes a board away.

use std::{
    thread::sleep,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use super::{
    accessibility::{BUTTON, audit},
    ensure, leaves_out,
    server::{does, field, press_button, signed_in},
};
use crate::phone::{Outcome, Phone};

/// From `sections.mjs` of the iPhone's checks.
const BOARD: &str = "Tour planning";
/// The first of the four usual columns, which is in view at first.
const FIRST: &str = "backlog";
const NEW_CARD: &str = "Title of the new card";
const TITLE: &str = "Title";
const DESCRIPTION: &str = "Description";

/// Another name each time, because the same server is there for the next run too.
pub(super) fn once(name: &str) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.map_or(0, |now| now.as_secs());
    format!("{name} {}", now % 100_000)
}

/// Waits until this column is the one in view.
fn column(phone: &Phone, name: &str) -> Outcome {
    let start = format!("{name}, ");
    phone.until(&format!("column “{name}” in view"), 15, || {
        let nodes = phone.app()?;
        let is_there = nodes.iter().any(|node| {
            let label = node.label();
            label.starts_with(&start) && label.ends_with(", in view")
        });
        Ok(is_there.then_some(()))
    })
}

fn open_board(phone: &Phone, name: &str) -> Outcome {
    phone.press("Boards")?;
    phone.press(name)?;
    column(phone, "Backlog")
}

/// A new card gets its place from its menu, and is in the next column after a swipe.
pub fn makes_and_moves(phone: &Phone) -> Outcome {
    let title = once("Rope");
    signed_in(phone)?;
    open_board(phone, BOARD)?;
    press_button(phone, "Add a card")?;
    field(phone, NEW_CARD)?;
    phone.set_text(NEW_CARD, &title)?;
    press_button(phone, "Add")?;
    phone.until("empty field for the next card", 10, || {
        Ok(field(phone, NEW_CARD)?.is_empty().then_some(()))
    })?;
    phone.press("Back")?;
    // Its row says more until the server has it.
    phone.find(&title)?;
    let menu = format!("Actions for {title}");
    audit(
        phone,
        "a board",
        &[("Add a card", BUTTON), (menu.as_str(), BUTTON)],
    )?;
    phone.picture("board")?;
    phone.press(&menu)?;
    phone.press("To do")?;
    column(phone, "Backlog")?;
    phone.until("column without the card", 15, || {
        Ok((!phone.shows(&title)?).then_some(()))
    })?;

    let list = phone.list()?.bounds;
    let (from, to) = (list.width() * 4 / 5, list.width() / 5);
    let (_, middle) = list.center();
    phone.shell(&format!("input swipe {from} {middle} {to} {middle} 200"))?;
    column(phone, "To do")?;
    phone.find(&title).map(drop)
}

/// A finger holds a card, takes it to the edge until the next column comes, and lets it go there.
/// One that only holds it gets the menu.
pub fn carries(phone: &Phone) -> Outcome {
    let title = once("Lamp");
    signed_in(phone)?;
    let args = format!(r#"{{"board": "@board", "column": "{FIRST}", "title": "{title}"}}"#);
    does("mira", "board.create_card", &args)?;
    open_board(phone, BOARD)?;
    let finger = |action: &str, x: i32, y: i32| {
        let event = format!("input motionevent {action} {x} {y}");
        phone.shell(&event).map(drop)
    };
    // A finger that comes while the rows still move means what was there before, as the app has it.
    let place = || {
        phone.until(&format!("“{title}” that stands still"), 15, || {
            let before = phone.find(&title)?.bounds;
            sleep(Duration::from_millis(500));
            let now = phone.find(&title)?.bounds;
            Ok((now == before).then(|| now.center()))
        })
    };
    // Longer than a long press takes.
    let held = Duration::from_secs(1);

    let (x, y) = place()?;
    finger("DOWN", x, y)?;
    sleep(held);
    finger("UP", x, y)?;
    phone.find("In progress")?;
    phone.press("Back")?;
    column(phone, "Backlog")?;

    if !leaves_out("carry") {
        let edge = phone.list()?.bounds.right - 6;
        let (x, y) = place()?;
        finger("DOWN", x, y)?;
        sleep(held);
        finger("MOVE", (x + edge) / 2, y)?;
        finger("MOVE", edge, y)?;
        // After 0.6 seconds the next column comes, and the one after that 1.2 seconds later.
        sleep(Duration::from_millis(800));
        finger("MOVE", x, y)?;
        phone.picture("board-carry")?;
        finger("UP", x, y)?;
    }
    column(phone, "To do")?;
    phone.find(&title)?;
    // It isn't only shown there. Whoever opens the board again begins at its first column.
    phone.press("Back")?;
    phone.press(BOARD)?;
    column(phone, "Backlog")?;
    let next = phone.find_start("To do, ")?;
    phone.press(next.label())?;
    column(phone, "To do")?;
    phone.find(&title).map(drop)
}

/// Somebody else changes the title that Theo is writing. Both are there, and Theo decides.
pub fn two_write(phone: &Phone) -> Outcome {
    let title = once("Stove");
    let theirs = title.replace("Stove", "Oven");
    let own = format!("{title} and gas");
    signed_in(phone)?;
    let args = format!(r#"{{"board": "@board", "column": "{FIRST}", "title": "{title}"}}"#);
    let card = does("mira", "board.create_card", &args)?;
    open_board(phone, BOARD)?;
    phone.press(&title)?;
    // The card is open. The title is a row there too.
    phone.find("Add a description")?;
    phone.press(&title)?;
    field(phone, TITLE)?;
    phone.set_text(TITLE, &own)?;
    phone.find("Not saved yet")?;
    ensure!(!phone.shows(&theirs)?, "nobody has written that yet");
    let args = format!(r#"{{"card": {card}, "revision": 0, "title": "{theirs}"}}"#);
    does("mira", "board.update_card", &args)?;
    phone.find(&theirs)?;
    let left = field(phone, TITLE)?;
    ensure!(left == own, "the field holds “{left}” now");
    phone.picture("two-titles")?;
    press_button(phone, "Use mine")?;
    // On the card again. Its row says more until the server has it.
    phone.find("Add a description")?;
    phone.find(&own).map(drop)
}

/// Somebody takes the board away while Theo writes on it.
pub fn loses_it(phone: &Phone) -> Outcome {
    const WORDS: &str = "Ask Nora first";
    let (name, title) = (once("Hut"), once("Roof"));
    signed_in(phone)?;
    let id = does("mira", "board.create", &format!(r#"{{"name": "{name}"}}"#))?;
    let args = format!(r#"{{"board": {id}, "column": "{FIRST}", "title": "{title}"}}"#);
    does("mira", "board.create_card", &args)?;
    open_board(phone, &name)?;
    phone.press(&title)?;
    phone.press("Add a description")?;
    field(phone, DESCRIPTION)?;
    phone.set_text(DESCRIPTION, WORDS)?;
    phone.find("Not saved yet")?;
    ensure!(!phone.shows("What you wrote")?, "the board is gone already");
    let args = format!(r#"{{"board": {id}, "revision": 0, "private": true, "members": []}}"#);
    does("mira", "board.share", &args)?;
    // Theo's own words are all that is left.
    phone.find("What you wrote")?;
    let nodes = phone.app()?;
    ensure!(
        nodes.iter().any(|node| node.label().contains(WORDS)),
        "what Theo wrote is gone"
    );
    phone.picture("board-lost")?;
    press_button(phone, "Discard")?;
    phone.until("end of the lost board", 15, || {
        let nodes = phone.app()?;
        let mut left = nodes.iter().map(|node| node.label());
        Ok((!left.any(|label| label == "What you wrote" || label.contains(&title))).then_some(()))
    })
}
