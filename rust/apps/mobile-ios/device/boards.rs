//! Boards with the real server. Theo may change them until somebody takes a board away. Each
//! run makes a card or a board of its own, so that none finds what another one has left.

use crate::{
    phone::{App, Kind, until},
    server::{does, leaves_out, lists, once},
};

/// From `sections.mjs`.
const BOARD: &str = "Tour planning";
/// The first of the four usual columns, which is in view at first.
const FIRST: &str = "backlog";

/// The open board of this name.
fn board(name: &str) -> App {
    let app = lists();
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
    let field = app.element(Kind::Area, "Title of the new card");
    field.tap();
    app.types(&title);
    app.element(Kind::Button, "Add").tap();
    // It stays open for the next card.
    until("the field is free for the next card", || {
        field.text().is_empty()
    });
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

/// A finger takes a card to the edge until the next column comes, and lets it go there.
pub fn carries() {
    let title = once("Lamp");
    let args = format!(r#"{{"board": "@board", "column": "{FIRST}", "title": "{title}"}}"#);
    does("mira", "board.create_card", &args);
    let app = board(BOARD);
    let card = app.element(Kind::Row, &title);
    card.wait();
    if !leaves_out("carry") {
        // After 0.6 seconds the next column comes, and the one after that 1.2 seconds later.
        card.carry_right(1.2);
    }
    app.element(Kind::Button, "Add a card").wait();
    let next = app.begins(Kind::Button, "To do, ");
    until("the finger at the edge has brought the next column", || {
        next.is_selected()
    });
    app.element(Kind::Row, &title).wait();
    // It isn't only shown there.
    app.back();
    app.begins(Kind::Row, BOARD).tap();
    app.begins(Kind::Button, "Backlog, ").tap();
    until("the card has left its column", || {
        !app.element(Kind::Row, &title).is_there()
    });
    app.begins(Kind::Button, "To do, ").tap();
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
    field.tap_behind();
    app.types(" and gas");
    let own = format!("{title} and gas");
    // They go on where they tapped.
    assert_eq!(field.text(), own);
    // Both came with the first letter, and need room below the field.
    app.shows("Not saved yet");
    app.element(Kind::Button, "Discard").wait();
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
