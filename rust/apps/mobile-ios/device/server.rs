//! The app with the real server, which `server.sh` starts and fills. `people.mjs` of the
//! Android app has the same names.
//!
//! A simulator keeps what the check before has left: the app is only signed out for the first
//! sign-in, and opens where it was then. So begin with [`lists`], and not with `open`.
//! `prove.sh` runs them in their order, and each also where it has to fail.

use std::{
    io::{Read, Write},
    net::TcpStream,
    thread::sleep,
    time::{Duration, Instant},
};

use crate::{
    check::{ADDRESS, given, open},
    phone::{App, Kind, PATIENCE, PAUSE},
};

const THEO: &str = "theo@example.test";
const PASSWORD: &str = "a-long-Fixture-passphrase-1";
const CHANNEL: &str = "north-ridge";
/// From `sections.mjs`.
const LAKE: &str = "lake-path";
/// What everybody in the workspace finds in the channel.
const FIRST: &str = "The hut is open until October.";
const ANSWER: &str = "We come on Friday";

/// Whether this run leaves out this step, so that the check has to fail.
pub fn leaves_out(step: &str) -> bool {
    given("AULORA_LOOK_FOR") == step
}

/// Somebody else does something on the server while the app is open: `act.mjs` says who there
/// is and what `args` are, as JSON. Returns what the server returned, as JSON too, and fails
/// if it refused. A run can leave the command out.
pub fn does(who: &str, command: &str, args: &str) -> String {
    if leaves_out(command) {
        return "null".into();
    }
    let body = format!(r#"{{"who": "{who}", "command": "{command}", "args": {args}}}"#);
    let length = body.len();
    let mut answer = String::new();
    let mut ask = || {
        let mut line = TcpStream::connect("127.0.0.1:38444")?;
        line.set_read_timeout(Some(Duration::from_secs(20)))?;
        // It ends the connection after its answer, so that is all there is to read.
        write!(
            line,
            "POST /act HTTP/1.0\r\nContent-Length: {length}\r\n\r\n{body}"
        )?;
        line.read_to_string(&mut answer)
    };
    ask().expect("act.mjs listens on this Mac");
    let (head, said) = answer.split_once("\r\n\r\n").expect("an answer in HTTP");
    assert!(
        head.split(' ').nth(1) == Some("200"),
        "{who} can't do {command}: {said}"
    );
    said.into()
}

/// The app with the lists of the workspace. It opens in the conversation, or whatever else it
/// was in when it ended, and then goes back from there as a person does.
pub fn lists() -> App {
    let app = open();
    go_back(&app);
    app
}

fn go_back(app: &App) {
    let list = app.begins(Kind::Row, CHANNEL);
    // UIKit's own name for it, whatever it says.
    let back = app.element(Kind::Button, "BackButton");
    let start = Instant::now();
    while !list.is_there() {
        assert!(
            start.elapsed().as_secs_f64() < PATIENCE,
            "the app doesn't show “{CHANNEL}”, and there is no way back to it"
        );
        if back.is_there() {
            back.tap();
        } else {
            sleep(PAUSE);
        }
    }
}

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
    let app = lists();
    app.begins(Kind::Row, CHANNEL).tap();
    app.contains(Kind::Row, FIRST).wait();
    app.element(Kind::Area, "Message").tap();
    app.types(ANSWER);
    app.element(Kind::Button, "Send").tap();
    // Once it isn't on its way any more, which its row would say.
    app.ends(Kind::Row, ANSWER).wait();
}

/// The app was ended in a conversation, and opens there again. Everything else is behind it.
pub fn returns() {
    let app = open();
    app.ends(Kind::Row, ANSWER).wait();
    go_back(&app);
    app.begins(Kind::Row, LAKE).wait();
}

/// Somebody writes while the app shows the channel.
pub fn hears() {
    const NEWS: &str = "The path along the lake is dry";
    let app = lists();
    app.begins(Kind::Row, LAKE).tap();
    app.element(Kind::Area, "Message").wait();
    let args = format!(r#"{{"channel": "@lake", "body": "{NEWS}"}}"#);
    does("mira", "chat.send", &args);
    app.contains(Kind::Row, NEWS).wait();
}
