//! The checks, and how the runner finds them.

use std::{
    any::Any,
    env, fs,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    thread::sleep,
    time::Instant,
};

use objc2::{
    class, msg_send,
    rc::{Allocated, Retained},
    runtime::{AnyClass, AnyObject, ClassBuilder, Sel},
    sel,
};
use objc2_foundation::{NSInteger, NSString, NSUInteger};

use crate::{
    account, boards, drive, meetings, notes,
    phone::{App, Held, Kind, PATIENCE, PAUSE, follow, hold, until},
    server, talk,
};

/// Runs when the runner loads this library, before it looks for tests.
#[used]
#[unsafe(link_section = "__DATA,__mod_init_func")]
static REGISTER: extern "C" fn() = register;

/// Makes a test case without any Objective-C. The runner also finds one that no compiler has
/// listed.
extern "C" fn register() {
    let Some(case) = AnyClass::get(c"XCTestCase") else {
        eprintln!("checks: there is no XCTestCase");
        return;
    };
    macro_rules! checks {
        ($class:literal: $($name:ident: $check:path),* $(,)?) => {
            if let Some(mut builder) = ClassBuilder::new($class, case) {
                $({
                    extern "C-unwind" fn test(case: &AnyObject, _: Sel) {
                        run(case, stringify!($name), $check);
                    }
                    // SAFETY: a test takes nothing beside itself and returns nothing.
                    unsafe {
                        builder.add_method(sel!($name), test as extern "C-unwind" fn(_, _));
                    }
                })*
                builder.register();
            }
        };
    }
    // prove.sh counts them.
    checks! { c"AuloraChecks":
        testShows: shows,
        testKeyboard: an_address_has_its_own_keyboard,
        testLinks: a_link_fills_in_the_server,
        testTurning: typing_goes_on_when_the_phone_is_turned,
        testServerAway: a_server_that_is_away_is_explained,
        testAudit: everyone_can_use_the_first_screen,
        // The last one by its name, which is the order in which they run: it signs in.
        testWatching: what_plays_stops_with_its_screen,
    }
    // Only with a server. prove.sh runs them by their names, and notices one that it forgot.
    checks! { c"AuloraServerChecks":
        testAccountLook: account::looks,
        testAccountSignOut: account::signs_out,
        testAccountTwo: account::signs_out_of_two,
        testServerRefused: server::refuses,
        testServerSignIn: server::signs_in,
        testServerStays: server::stays,
        testServerLate: server::fills_late,
        testServerMessage: server::writes,
        testServerReturns: server::returns,
        testServerNews: server::hears,
        testServerGivesUp: server::gives_up,
        testTalkAnswer: talk::answers,
        testTalkMembers: talk::leads_to_members,
        testTalkReaction: talk::reacts,
        testTalkPhoto: talk::sends_a_photo,
        testTalkSearch: talk::searches,
        testTalkNoCalls: talk::explains_calls,
        testTalkAudit: talk::everyone_can_use_it,
        testTalkTitle: talk::keeps_the_title,
        testBoardMove: boards::makes_and_moves,
        testBoardCarry: boards::carries,
        testBoardTwoWrite: boards::two_write,
        testBoardLost: boards::loses_it,
        testMeetingComes: meetings::comes_and_goes,
        testMeetingPlan: meetings::plans,
        testDriveAdds: drive::adds_a_photo,
        testDriveReads: drive::finds_and_reads,
        testNoteWrite: notes::writes,
        testNoteTwoWrite: notes::two_write,
        testNoteStays: notes::stays,
        testNoteOpens: notes::opens_late,
        testNoteGrows: notes::grows,
        testNoteLost: notes::loses_them,
        testNoteTyping: notes::typing,
    }
    // Only for the probe, which has faults on purpose.
    checks! { c"AuloraProbeChecks":
        testAudit: finds_faults,
        testCall: a_call_keeps_what_has_to_be_seen,
    }
}

/// A panic is a failed check, and must not go on through Objective-C.
fn run(case: &AnyObject, name: &str, check: fn()) {
    if let Err(why) = catch_unwind(AssertUnwindSafe(check)) {
        fail(case, &words(&*why));
    }
    // XCTest notices some failures by itself.
    // SAFETY: a test that runs has a run, which counts them.
    let failures: NSUInteger = unsafe {
        let run: Option<Retained<AnyObject>> = msg_send![case, testRun];
        run.map_or(0, |run| msg_send![&*run, failureCount])
    };
    if failures > 0 {
        // Another panic would end the runner, and with it the reason for this failure.
        let kept = catch_unwind(|| {
            let pictures = format!("{}-{name}", given("AULORA_PICTURES"));
            App::keep(&given("AULORA_APP"), &pictures)
        });
        let kept = kept.unwrap_or_else(|why| words(&*why));
        eprintln!("checks: the screen of this failure is {kept}");
    }
}

pub fn words(why: &(dyn Any + Send)) -> String {
    let text = why.downcast_ref::<String>().map(String::as_str);
    let text = text.or_else(|| why.downcast_ref::<&str>().copied());
    text.unwrap_or("a check failed without saying why").into()
}

fn fail(case: &AnyObject, why: &str) {
    const ASSERTION: NSInteger = 0;
    let why = NSString::from_str(why);
    // SAFETY: XCTIssue's initializer and XCTestCase's method, with what they expect.
    unsafe {
        let issue: Allocated<AnyObject> = msg_send![class!(XCTIssue), alloc];
        let issue: Retained<AnyObject> =
            msg_send![issue, initWithType: ASSERTION, compactDescription: &*why];
        let () = msg_send![case, recordIssue: &*issue];
    }
}

/// What `prove.sh` gave.
pub fn given(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name} is missing"))
}

pub fn open() -> App {
    App::open(&given("AULORA_APP"))
}

/// The only one that also runs on the probe, where it once looks for what isn't there.
fn shows() {
    open().shows(&given("AULORA_LOOK_FOR"));
}

/// So that nobody trusts an audit that finds nothing anywhere.
fn finds_faults() {
    let app = open();
    app.shows("Ready");
    app.audit(&given("AULORA_PICTURES"));
}

/// The sentences about a transcript stay above everything that scrolls, or somebody would be heard
/// who couldn't read them. With the largest letters the way out and the first person stay too. The
/// probe's title says what the app would tell the engine. If the run says "covered", another call
/// rings on top of the sentences, and this has to fail. If it says "hidden", the app hides itself
/// as for the app switcher, and neither this call nor one that rings then may be seen. With
/// "pages" there is no call, but a stack whose page is another one several times before anybody
/// sees it.
fn a_call_keeps_what_has_to_be_seen() {
    const LARGEST: &str = "UICTContentSizeCategoryAccessibilityXXXL";
    let what = given("AULORA_LOOK_FOR");
    let said = match what.as_str() {
        "hidden" => Some("Nothing can be seen"),
        "pages" => Some("The pages keep still"),
        _ => None,
    };
    if let Some(said) = said {
        return App::open_call(&given("AULORA_APP"), &what, None).shows(said);
    }
    for letters in [None, Some(LARGEST)] {
        let app = App::open_call(&given("AULORA_APP"), &what, letters);
        let notice = app.with_words("This call is being transcribed.");
        let leave = app.element(Kind::Button, "Leave call");
        notice.wait();
        let size = letters.unwrap_or("usual letters");
        app.shows("It can be read");
        assert!(leave.is_in_view(), "with {size} nobody finds the way out");
        let first = app.with_words("Theo Park");
        assert!(first.is_in_view(), "with {size} nobody sees who is there");
        for _ in 0..6 {
            app.scroll();
        }
        assert!(!first.is_in_view(), "with {size} nothing has scrolled");
        assert!(notice.is_in_view(), "with {size} the sentences scroll away");
        assert!(leave.is_in_view(), "with {size} the way out scrolls away");
        app.shows("It can be read");
        // What had no room is at the end.
        let share = app.element(Kind::Button, "Share screen");
        assert!(share.is_in_view(), "with {size} the other buttons are gone");
    }
}

pub const ADDRESS: &str = "Server address";

/// Only the keyboard for addresses has this key beside the letters.
fn an_address_has_its_own_keyboard() {
    let app = open();
    app.element(Kind::Field, ADDRESS).tap();
    app.element(Kind::Key, "/").wait();
}

/// Someone turns the phone while they type.
fn typing_goes_on_when_the_phone_is_turned() {
    let app = open();
    let field = app.element(Kind::Field, ADDRESS);
    field.tap();
    app.types("chat.exam");
    for (held, more, all) in [
        (Held::Sideways, "ple.or", "chat.example.or"),
        (Held::Upright, "g", "chat.example.org"),
    ] {
        hold(held);
        // Without another tap, so the focus and the cursor have to be where they were.
        app.types(more);
        assert_eq!(field.text(), all);
    }
}

/// A link that starts the app comes another way than one that finds it open.
fn a_link_fills_in_the_server() {
    let app = open();
    app.element(Kind::Field, ADDRESS).wait();
    app.end();
    for (how, server) in [("started", "one.example.org"), ("found", "two.example.org")] {
        follow(&format!("aulora://connect?server={server}"));
        // It says so in words too, and the field has to agree with them.
        app.with_words(&format!("A link has filled in {server}."))
            .wait();
        let address = app.element(Kind::Field, ADDRESS).text();
        let wanted = format!("https://{server}");
        assert_eq!(address, wanted, "from a link that {how} the app");
    }
}

/// Goes through the network's thread and back.
fn a_server_that_is_away_is_explained() {
    let app = open();
    app.element(Kind::Field, ADDRESS).tap();
    // Nobody listens there.
    app.types("http://127.0.0.1:9");
    app.element(Kind::Button, "Continue").tap();
    app.shows("Can’t reach that server. Check the address and your connection.");
    assert_eq!(
        app.element(Kind::Field, ADDRESS).text(),
        "http://127.0.0.1:9"
    );
}

fn everyone_can_use_the_first_screen() {
    let app = open();
    app.element(Kind::Field, ADDRESS).wait();
    for held in [Held::Sideways, Held::Upright] {
        app.turn(held, "Add a workspace");
        let way = match held {
            Held::Sideways => "sideways",
            Held::Upright => "upright",
        };
        app.audit(&format!("{}-{way}", given("AULORA_PICTURES")));
    }
}

/// What the app says about its player: `write_down` in play.rs.
struct Player(PathBuf);

impl Player {
    fn new() -> Self {
        let file = env::temp_dir().join("how-the-player-is");
        // Of an earlier start.
        let _ = fs::remove_file(&file);
        Self(file)
    }

    /// Until it has played for a second. "Pause" is there too while it only waits for its file, and
    /// if that never comes, nobody would notice.
    fn moves_on(&self, what: &str, kind: &str) {
        /// A value of `AVPlayerTimeControlStatus`. 0 is a pause, and 1 waits.
        const PLAYS: &str = "2";
        let start = Instant::now();
        let mut from = f64::INFINITY;
        loop {
            let said = fs::read_to_string(&self.0).unwrap_or_default();
            let mut parts = said.split(' ');
            let is_it = parts.next() == Some(kind);
            let at = parts.next().and_then(|at| at.parse::<f64>().ok());
            let plays = parts.next() == Some(PLAYS);
            if let Some(at) = at.filter(|_| is_it && plays) {
                from = from.min(at);
                if at >= from + 1. {
                    return;
                }
            }
            assert!(
                start.elapsed().as_secs_f64() < PATIENCE,
                "{what} doesn't move on. Its kind, its place in seconds, whether it plays (2) or \
                 waits (1), AVFoundation's status (2 is a failure) and its error: “{said}”"
            );
            sleep(PAUSE);
        }
    }
}

/// In the offline demo that the app has for the stores, because nothing here runs a server.
fn what_plays_stops_with_its_screen() {
    let player = Player::new();
    let said = player.0.to_str().expect("a path without odd letters");
    let app = App::open_telling(&given("AULORA_APP"), said);
    app.element(Kind::Field, ADDRESS).tap();
    app.types("demo.aulora.example");
    app.element(Kind::Button, "Continue").tap();
    app.element(Kind::Field, "Email").tap();
    app.types("review@example.test");
    app.element(Kind::Secret, "Password").tap();
    app.types("any");
    app.element(Kind::Button, "Sign in").tap();
    app.with_words("design").tap();
    for (file, kind, ending) in [
        ("Sunrise.mp4", "Video", "mp4"),
        ("Waves.wav", "Sound", "wav"),
    ] {
        let open_file = || {
            app.tap_seen(&app.with_words(&format!("{file}, {kind}, ")));
            app.with_words(&format!("Open {file}")).tap();
        };
        let play = app.element(Kind::Button, "Play");
        let pause = app.element(Kind::Button, "Pause");
        open_file();
        assert!(!pause.comes(1.), "{file} plays before anyone said so");
        play.tap();
        // iOS hides its controls after a moment, and shows them when someone touches the film.
        let controls = || {
            (0..5).any(|_| {
                pause.comes(2.) || {
                    app.touch(0.5, 0.3);
                    pause.comes(1.)
                }
            })
        };
        player.moves_on(file, ending);
        // The buttons of a film are iOS's, and nobody knows how long they still stay. Those that a
        // touch has just brought stay for long enough. A sound has buttons that never hide.
        let is_fresh = if kind == "Sound" {
            pause.comes(5.)
        } else {
            (0..5).any(|_| {
                until("the film hides its buttons", || !pause.is_there());
                app.touch(0.5, 0.3);
                pause.comes_briefly(2.)
            })
        };
        assert!(is_fresh, "{file} has no button for a pause");
        app.touch_at_once(&pause);
        assert!(play.comes(5.), "{file} can't be paused");
        assert!(!pause.comes(2.), "{file} goes on by itself after a pause");
        play.tap();
        assert!(controls(), "{file} doesn't go on");
        player.moves_on(file, ending);
        app.go_back();
        // Whoever opens it again begins anew, so the player of the first time is gone.
        open_file();
        play.wait();
        assert!(!pause.comes(3.), "{file} still plays after its screen");
        app.go_back();
    }
    // Both have their buttons in the message itself, and only one of them plays.
    let button = |words: &str| app.element(Kind::Button, words);
    button("Play Sunrise.mp4").tap();
    let film = button("Play Sunrise.mp4");
    until("the film begins in its message", || !film.is_there());
    player.moves_on("the film in its message", "mp4");
    button("Play Waves.wav").tap();
    let pause = button("Pause Waves.wav");
    assert!(pause.comes(10.), "the sound doesn't play in its message");
    assert!(film.comes(5.), "the film still plays beside the sound");
    player.moves_on("the sound in its message", "wav");
    pause.tap();
    let play = button("Play Waves.wav");
    assert!(play.comes(5.), "the sound can't be paused in its message");
    assert!(
        !pause.comes(2.),
        "the sound goes on by itself after a pause"
    );
    play.tap();
    pause.wait();
    // Whoever comes back finds nothing that plays.
    app.go_back();
    app.with_words("design").tap();
    assert!(play.comes(10.), "the sound can't be played again");
    assert!(
        !pause.comes(2.),
        "the sound still plays after its conversation"
    );
}
