//! Boards with the real server. Theo may change them until somebody takes a board away. Each
//! run makes a card or a board of its own, so that none finds what another one has left.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::{
    check::open,
    phone::{App, Kind},
    server::{does, leaves_out},
};

/// From `sections.mjs`.
const BOARD: &str = "Tour planning";
/// The first of the four usual columns, which is in view at first.
const FIRST: &str = "backlog";

/// Short enough that a tap in the middle of its field is behind it.
fn once(name: &str) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.expect("it is after 1970").as_secs();
    format!("{name} {}", now % 100_000)
}

/// The open board of this name.
fn board(name: &str) -> App {
    let app = open();
    app.begins(Kind::Row, "Boards").tap();
    app.begins(Kind::Row, name).tap();
    app.begins(Kind::Button, "Backlog, ").wait();
    app
}

/// A new card gets its place with a long press, and is in the next column after a swipe.
pub fn makes_and_moves() {
    let title = once("Rope");
    let app = board(BOARD);
    app.element(Kind::Button, "Add a card").tap();
    app.element(Kind::Area, "Title of the new card").tap();
    app.types(&title);
    app.element(Kind::Button, "Add").tap();
    // It stays open for the next card.
    app.back();
    // Its row says more until the server has it.
    app.element(Kind::Row, &title).hold();
    app.element(Kind::Button, "Move to").tap();
    if leaves_out("move") {
        app.element(Kind::Button, "In progress").tap();
    } else {
        app.element(Kind::Button, "To do").tap();
    }
    app.swipe_left();
    app.begins(Kind::Button, "To do, ").wait();
    app.element(Kind::Row, &title).wait();
}

/// Somebody else changes the title that Theo is writing. Both are there, and Theo decides.
pub fn two_write() {
    let title = once("Stove");
    let theirs = title.replace("Stove", "Oven");
    let args = format!(r#"{{"board": "@board", "column": "{FIRST}", "title": "{title}"}}"#);
    let card = does("mira", "board.create_card", &args);
    let app = board(BOARD);
    app.element(Kind::Row, &title).tap();
    // The card is open. The title is a row there too.
    app.element(Kind::Row, "Add a description").wait();
    app.element(Kind::Row, &title).tap();
    let field = app.element(Kind::Area, "Title");
    field.tap();
    app.types(" and gas");
    let own = format!("{title} and gas");
    assert_eq!(field.text(), own);
    let args = format!(r#"{{"card": {card}, "revision": 0, "title": "{theirs}"}}"#);
    does("mira", "board.update_card", &args);
    app.contains(Kind::Text, &theirs).wait();
    assert_eq!(
        field.text(),
        own,
        "the field was changed under Theo's hands"
    );
    app.element(Kind::Button, "Use mine").tap();
    // On the card again. Its row says more until the server has it.
    app.element(Kind::Row, &own).wait();
}

/// Somebody takes the board away while Theo writes on it.
pub fn loses_it() {
    let (name, title) = (once("Hut"), once("Roof"));
    let id = does("mira", "board.create", &format!(r#"{{"name": "{name}"}}"#));
    let args = format!(r#"{{"board": {id}, "column": "{FIRST}", "title": "{title}"}}"#);
    does("mira", "board.create_card", &args);
    let app = board(&name);
    app.element(Kind::Row, &title).tap();
    app.element(Kind::Row, "Add a description").tap();
    app.element(Kind::Area, "Description").tap();
    app.types("Ask Nora first");
    let args = format!(r#"{{"board": {id}, "revision": 0, "private": true, "members": []}}"#);
    does("mira", "board.share", &args);
    // Theo's own words are all that is left.
    app.contains(Kind::Text, "Ask Nora first").wait();
    app.element(Kind::Button, "Copy").wait();
    app.element(Kind::Button, "Discard").tap();
    let left = app.contains(Kind::Row, &title);
    assert!(!left.is_there(), "a card of the lost board is still there");
}
