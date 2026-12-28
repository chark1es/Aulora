//! The app with the real server, which `server.sh` starts and fills. `people.mjs` of the
//! Android app has the same names.
//!
//! A simulator keeps what the check before has left: the app is only signed out for the first
//! sign-in. `prove.sh` runs them in their order, and each also where it has to fail.

use crate::{
    check::{ADDRESS, given, open},
    phone::{App, Kind},
};

const THEO: &str = "theo@example.test";
const PASSWORD: &str = "a-long-Fixture-passphrase-1";
const CHANNEL: &str = "north-ridge";
/// What everybody in the workspace finds in the channel.
const FIRST: &str = "The hut is open until October.";
const ANSWER: &str = "We come on Friday";

/// To the way in of the server.
fn choose(app: &App) {
    app.element(Kind::Field, ADDRESS).tap();
    app.types(&given("AULORA_SERVER"));
    app.element(Kind::Button, "Continue").tap();
}

/// While the simulator doesn't know who issued the certificate.
pub fn refuses() {
    let app = open();
    choose(&app);
    app.begins(Kind::Text, "This phone doesn’t know who issued")
        .wait();
}

/// All the way to the lists.
pub fn signs_in() {
    let app = open();
    choose(&app);
    app.element(Kind::Field, "Email").tap();
    app.types(THEO);
    app.element(Kind::Secret, "Password").tap();
    app.types(PASSWORD);
    app.element(Kind::Button, "Sign in").tap();
    app.begins(Kind::Row, CHANNEL).wait();
}

/// The app was ended, and opens without asking anybody anything.
pub fn stays() {
    open().begins(Kind::Row, CHANNEL).wait();
}

pub fn writes() {
    let app = open();
    app.begins(Kind::Row, CHANNEL).tap();
    app.contains(Kind::Row, FIRST).wait();
    app.element(Kind::Area, "Message").tap();
    app.types(ANSWER);
    app.element(Kind::Button, "Send").tap();
    // Once it isn't on its way any more, which its row would say.
    app.ends(Kind::Row, ANSWER).wait();
}
