//! Files of the workspace with the real server. `files.mjs` of the Android app has put a table of
//! Mira's into the channel. This server can't draw PDFs, so no check looks at one.

use crate::{
    check::given,
    phone::{App, Element, Kind, until},
    server::{Audits, CHANNEL, after, asks, go_back, leaves_out, lists, number, reads, way_back},
    talk::is_without_place,
};

const TABLE: &str = "huts.csv, Mira Solen, ";
/// The first rows of Drive.
pub const OWN: &str = "My files";

fn drive() -> App {
    let app = lists();
    app.element(Kind::Row, "Drive").tap();
    // The lists before have the channel too.
    app.element(Kind::Row, OWN).wait();
    app
}

/// A table of somebody else's: by its name, a few columns at a time, and a whole row.
pub fn finds_and_reads() {
    const FIRST: &str = "Row 2, Column A: Mera, Column B: 12, Column C: May";
    let mut audits = Audits::default();
    let app = drive();
    audits.look(&app, "drive");
    app.element(Kind::Search, "Find a file by name").tap();
    app.types("hut");
    let found = app.begins(Kind::Row, TABLE);
    found.wait();
    until("only what was found is there", || {
        !app.element(Kind::Row, OWN).is_there()
    });
    found.tap();

    let first = app.element(Kind::Row, FIRST);
    first.wait();
    audits.look(&app, "table");
    first.tap();
    // This one isn't among the first columns.
    app.element(Kind::Row, "40, Column D").wait();
    way_back(&app).tap();
    first.wait();
    if !leaves_out("columns") {
        app.element(Kind::Row, "Columns, A to C").tap();
        app.element(Kind::Row, "D").tap();
    }
    app.element(Kind::Row, "Row 2, Column D: 40").wait();
    go_back(&app);
    audits.end();
}

/// What was saved last, of all that Mira may read.
fn newest() -> String {
    asks("mira", "files.list", r#"{"place": {"kind": "recent"}}"#)
}

/// A photo that says where it was taken, for a channel. Nobody gets it before Theo has answered,
/// and what Mira gets then doesn't say it.
pub fn adds_a_photo() {
    const ID: &str = r#""id":""#;
    const REVISION: &str = r#""revision":"#;
    let photo = std::fs::read(given("AULORA_PHOTO")).expect("prove.sh has made a photo");
    let before = newest();
    let before = after(&before, ID);
    let app = drive();
    app.begins(Kind::Row, CHANNEL).tap();
    app.begins(Kind::Row, TABLE).wait();
    app.element(Kind::Button, "Add").tap();
    app.element(Kind::Row, "Photos").tap();
    app.own_photo().touch();
    // The word for it differs between versions of iOS. The list behind the sheet has a button
    // “Add” too.
    let take = || -> Element {
        let done = app.element(Kind::Button, "Done");
        if done.is_there() {
            done
        } else {
            app.last(Kind::Button, "Add")
        }
    };
    until("the photo can be taken", || take().is_enabled());
    take().tap();

    let clean = app.element(Kind::Button, "Add without the place");
    clean.wait();
    let mut audits = Audits::default();
    audits.look(&app, "question");
    assert_eq!(
        after(&newest(), ID),
        before,
        "others have the photo before the answer"
    );
    if leaves_out("answer") {
        app.element(Kind::Button, "Add nothing").tap();
    } else {
        clean.tap();
    }
    until("Mira sees the photo", || after(&newest(), ID) != before);
    let added = newest();
    let name = after(&added, r#""name":""#);
    app.begins(Kind::Row, &format!("{name}, You, ")).wait();
    let mut sent = reads("mira", after(&added, ID), number(&added, REVISION));
    if leaves_out("cleaning") {
        sent.clone_from(&photo);
    }
    is_without_place(&photo, &sent);
    go_back(&app);
    audits.end();
}
