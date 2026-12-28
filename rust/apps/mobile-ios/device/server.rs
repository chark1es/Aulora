//! The app with the real server, which `server.sh` starts and fills. `people.mjs` of the
//! Android app has the same names.
//!
//! A simulator keeps what the check before has left: the app is only signed out for the first
//! sign-in, and opens where it was then. So begin with [`lists`], and not with `open`.
//! `prove.sh` runs each also where it has to fail. Several share one start of the runner, by the
//! alphabet, so none may need what another one has left, except for being signed in.

use std::{
    any::Any,
    env, fs,
    io::{Read, Write},
    net::TcpStream,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    thread::sleep,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use crate::{
    check::{ADDRESS, given, open, words},
    drive::OWN,
    phone::{App, Element, Kind, PATIENCE, PAUSE, until},
};

pub const THEO: &str = "theo@example.test";
pub const MIRA: &str = "owner@example.test";
const PASSWORD: &str = "a-long-Fixture-passphrase-1";
pub const CHANNEL: &str = "north-ridge";
/// From `sections.mjs`.
pub const LAKE: &str = "lake-path";
/// What everybody in the workspace finds in the channel.
pub const FIRST: &str = "The hut is open until October.";

/// Whether this run leaves out this step, so that the check has to fail. `prove.sh` looks for
/// these words: a check that fails before it gets here has noticed nothing.
pub fn leaves_out(step: &str) -> bool {
    let is_out = given("AULORA_LOOK_FOR") == step;
    if is_out {
        eprintln!("checks: this run leaves out {step}");
    }
    is_out
}

/// Somebody else does something on the server while the app is open: `act.mjs` says who there
/// is and what `args` are, as JSON. Returns what the server returned, as JSON too, and fails
/// if it refused. A run can leave the command out.
pub fn does(who: &str, command: &str, args: &str) -> String {
    if leaves_out(command) {
        return "null".into();
    }
    let body = format!(r#"{{"who": "{who}", "command": "{command}", "args": {args}}}"#);
    text(act(&body))
}

/// What the server tells somebody else, as JSON.
pub fn asks(who: &str, query: &str, args: &str) -> String {
    let body = format!(r#"{{"who": "{who}", "query": "{query}", "args": {args}}}"#);
    text(act(&body))
}

/// The bytes that somebody else gets of a file in a message.
pub fn fetches(who: &str, file: &str) -> Vec<u8> {
    act(&format!(r#"{{"who": "{who}", "file": "{file}"}}"#))
}

/// The bytes that somebody else gets of this version of a file in Drive. Versions have their
/// numbers from all files together.
pub fn reads(who: &str, file: &str, revision: u64) -> Vec<u8> {
    act(&format!(
        r#"{{"who": "{who}", "content": {{"file": "{file}", "revision": {revision}}}}}"#
    ))
}

fn text(said: Vec<u8>) -> String {
    String::from_utf8(said).expect("JSON is text")
}

/// The text that begins behind `start` in what the server said, up to the next quotation mark.
/// That is enough for an ID.
pub fn after<'a>(said: &'a str, start: &str) -> &'a str {
    let rest = said.split_once(start).map(|(_, rest)| rest);
    let text = rest.and_then(|rest| rest.split('"').next());
    text.unwrap_or_else(|| panic!("the server said nothing with {start}"))
}

/// The same for a number, up to whatever comes behind it.
pub fn number(said: &str, start: &str) -> u64 {
    let rest = said.split_once(start).map(|(_, rest)| rest);
    let digits = rest.map(|rest| rest.split(|one: char| !one.is_ascii_digit()).next());
    let found = digits.flatten().and_then(|digits| digits.parse().ok());
    found.unwrap_or_else(|| panic!("the server said no number with {start}"))
}

/// The same words with a number, so that no check finds what an earlier one has left.
pub fn once(words: &str) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let now = now.expect("it is after 1970").as_secs();
    format!("{words} {}", now % 100_000)
}

fn act(body: &str) -> Vec<u8> {
    let length = body.len();
    let mut answer = Vec::new();
    let mut ask = || {
        let mut line = TcpStream::connect("127.0.0.1:38444")?;
        line.set_read_timeout(Some(Duration::from_secs(20)))?;
        // It ends the connection after its answer, so that is all there is to read.
        write!(
            line,
            "POST /act HTTP/1.0\r\nContent-Length: {length}\r\n\r\n{body}"
        )?;
        line.read_to_end(&mut answer)
    };
    ask().expect("act.mjs listens on this Mac");
    let end = answer.windows(4).position(|part| part == b"\r\n\r\n");
    let said = answer.split_off(end.expect("an answer in HTTP") + 4);
    let head = String::from_utf8_lossy(&answer);
    assert!(
        head.split(' ').nth(1) == Some("200"),
        "act.mjs can't do {body}: {}",
        String::from_utf8_lossy(&said)
    );
    said
}

/// Apple's look at several screens. One that has a problem doesn't hide the next.
#[derive(Default)]
pub struct Audits(Vec<String>);

impl Audits {
    /// At what the app shows now, which this names.
    pub fn look(&mut self, app: &App, screen: &str) {
        let pictures = format!("{}-{screen}", given("AULORA_PICTURES"));
        let looked = catch_unwind(AssertUnwindSafe(|| app.audit(&pictures)));
        let why = looked.map_err(|why: Box<dyn Any + Send>| words(&*why));
        self.0
            .extend(why.err().map(|why| format!("{screen}: {why}")));
    }

    pub fn end(self) {
        assert!(self.0.is_empty(), "{}", self.0.join(". "));
    }
}

/// The app with the lists of the workspace. It opens in the conversation, or whatever else it
/// was in when it ended, and then goes back from there as a person does.
pub fn lists() -> App {
    let app = open();
    go_back(&app);
    app
}

/// The arrow in the bar.
pub fn way_back(app: &App) -> Element {
    // UIKit's own name for it, whatever it says.
    app.element(Kind::Button, "BackButton")
}

pub fn go_back(app: &App) {
    // The first channel. The others can be below the screen.
    let list = app.begins(Kind::Row, LAKE);
    // Drive lists the channels too.
    let drive = app.element(Kind::Row, OWN);
    let back = way_back(app);
    let start = Instant::now();
    while !list.is_there() || drive.is_there() {
        assert!(
            start.elapsed().as_secs_f64() < PATIENCE,
            "the app doesn't show “{LAKE}”, and there is no way back to it"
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
    signs_in_as(&open(), THEO);
}

/// From where the app asks for the server.
pub fn signs_in_as(app: &App, email: &str) {
    choose(app);
    app.element(Kind::Field, "Email").tap();
    app.types(email);
    app.element(Kind::Secret, "Password").tap();
    app.types(PASSWORD);
    app.element(Kind::Button, "Sign in").tap();
    app.begins(Kind::Row, LAKE).wait();
}

/// The app was ended, and opens without asking anybody anything.
pub fn stays() {
    lists();
}

pub fn writes() {
    let answer = once("We come on Friday");
    let app = lists();
    app.open_row(CHANNEL);
    app.contains(Kind::Row, FIRST).wait();
    app.element(Kind::Area, "Message").tap();
    app.types(&answer);
    app.element(Kind::Button, "Send").tap();
    // Once it isn't on its way any more, which its row would say.
    app.ends(Kind::Row, &answer).wait();
}

/// The app was ended in a conversation, and opens there again. Everything else is behind it.
pub fn returns() {
    let app = lists();
    if !leaves_out("conversation") {
        app.open_row(CHANNEL);
        app.element(Kind::Area, "Message").wait();
    }
    let app = open();
    app.element(Kind::Area, "Message").wait();
    app.shows(CHANNEL);
    go_back(&app);
    app.begins(Kind::Row, LAKE).wait();
}

/// The app, while nothing comes from the disk or the server. [`Hold::go_on`] lets it come.
pub struct Hold(PathBuf);

impl Hold {
    pub fn open() -> (App, Self) {
        let file = env::temp_dir().join(once("aulora-hold").replace(' ', "-"));
        fs::write(&file, "").expect("the runner has a folder of its own");
        let app = App::open_held(&given("AULORA_APP"), &file.to_string_lossy());
        (app, Self(file))
    }

    pub fn go_on(self) {
        fs::remove_file(&self.0).expect("the file is still there");
    }
}

/// iOS looks at the lists before there is a row in them, as it can on every slow start. It has to
/// find the rows that come after that.
pub fn fills_late() {
    lists();
    let (app, hold) = Hold::open();
    app.element(Kind::Button, "Search").wait();
    let row = app.begins(Kind::Row, LAKE);
    let is_early = row.is_there();
    if !leaves_out("rows") {
        hold.go_on();
    }
    assert!(
        !is_early,
        "the rows came before anybody had looked, so this shows nothing"
    );
    row.wait();
}

/// The app ends right after it has opened a conversation again, as it would with one that it can't
/// show. The start after that opens the lists and says why.
pub fn gives_up() {
    let app = lists();
    app.open_row(CHANNEL);
    app.element(Kind::Area, "Message").wait();
    let mut app = open();
    if !leaves_out("end") {
        // At once: a page that was there for ten seconds counts as a good one.
        app = open();
    }
    // The line stands in a row above the lists.
    until("the app says why the page is closed", || {
        let kinds = [Kind::Text, Kind::Row].into_iter();
        let mut lines = kinds.map(|kind| app.contains(kind, "The last page was closed"));
        lines.any(|line| line.is_there())
    });
    app.open_row(CHANNEL);
    app.element(Kind::Area, "Message").wait();
    go_back(&app);
}

/// Somebody writes while the app shows the channel.
pub fn hears() {
    let news = once("The path along the lake is dry");
    let app = lists();
    app.begins(Kind::Row, LAKE).tap();
    app.element(Kind::Area, "Message").wait();
    let args = format!(r#"{{"channel": "@lake", "body": "{news}"}}"#);
    does("mira", "chat.send", &args);
    app.contains(Kind::Row, &news).wait();
}
