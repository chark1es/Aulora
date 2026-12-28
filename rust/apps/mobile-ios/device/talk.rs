//! Conversations with the real server: answering, reacting, photos and searching. Mira writes
//! meanwhile. Each check makes words of its own, so that none finds what another one has left.

use objc2_foundation::NSSize;

use crate::{
    check::given,
    phone::{App, Kind, photograph, until},
    server::{
        Audits, CHANNEL, FIRST, LAKE, after, asks, does, fetches, go_back, leaves_out, lists, once,
        way_back,
    },
};

const MIRA: &str = "Mira Solen";
/// From `sections.mjs`: a voice channel, one where only [`searches`] writes, and one with a photo.
const FIRE: &str = "fireside";
const MARKS: &str = "trail-marks";
const VIEWS: &str = "hut-views";

/// Mira writes in the channel that has this name in `ids.json`.
fn says(channel: &str, words: &str) -> String {
    let args = format!(r#"{{"channel": "@{channel}", "body": "{words}"}}"#);
    does("mira", "chat.send", &args)
}

fn open(channel: &str) -> App {
    let app = lists();
    app.begins(Kind::Row, channel).tap();
    let field = app.element(Kind::Area, "Message");
    // A check that failed can have left words there, which would stand before those of this one.
    if !field.text().is_empty() {
        app.element(Kind::Button, "Send").tap();
        until("the words from before are gone", || field.text().is_empty());
    }
    app
}

/// Theo reads what Mira has just written, and answers that message and no other.
pub fn answers() {
    let (said, own) = (once("Who brings the rope"), once("It is in the car"));
    let app = open(LAKE);
    says("lake", &said);
    app.contains(Kind::Row, &said).tap();
    if leaves_out("reply") {
        way_back(&app).tap();
    } else {
        app.element(Kind::Row, "Reply").tap();
        app.begins(Kind::Text, &format!("Replying to {MIRA}: {said}"))
            .wait();
    }
    app.element(Kind::Area, "Message").tap();
    app.types(&own);
    app.element(Kind::Button, "Send").tap();
    // Nothing follows once the server has it.
    app.ends(Kind::Row, &format!(", in reply to {MIRA}: {said}: {own}"))
        .wait();
}

/// A finger that goes across the messages leads to the members, and going back to the messages.
pub fn leads_to_members() {
    let app = open(LAKE);
    if !leaves_out("swipe") {
        app.swipe_left();
    }
    app.shows("Members");
    app.begins(Kind::Row, MIRA).wait();
    way_back(&app).tap();
    app.element(Kind::Area, "Message").wait();
}

/// One emoji out of all, found by its name and said by it. Then Mira takes the same one.
pub fn reacts() {
    let said = once("The hut has a new roof");
    let app = open(LAKE);
    let sent = says("lake", &said);
    app.contains(Kind::Row, &said).tap();
    app.element(Kind::Row, "More emojis…").tap();
    app.element(Kind::Search, "Search emojis").tap();
    let name = if leaves_out("rocket") {
        "anchor"
    } else {
        "rocket"
    };
    app.types(name);
    app.element(Kind::Button, name).tap();
    app.ends(Kind::Row, &format!("{said}. rocket 1 reaction, with yours"))
        .wait();
    let message = after(&sent, r#""id":""#);
    let args = format!(r#"{{"message": "{message}", "emoji": "🚀", "on": true}}"#);
    does("mira", "chat.react", &args);
    app.ends(
        Kind::Row,
        &format!("{said}. rocket 2 reactions, with yours"),
    )
    .wait();
    let bare = app.contains(Kind::Row, "🚀");
    assert!(!bare.is_there(), "a row is read with the sign itself");
}

/// Fails if what others get of the photo of `photo.mjs` still says where it was taken, or isn't
/// the same picture.
pub fn is_without_place(photo: &[u8], sent: &[u8]) {
    const SECRETS: [&str; 2] = ["AuloraTestCamera", "AuloraTestPlace"];
    let has = |bytes: &[u8], word: &str| {
        let mut parts = bytes.windows(word.len());
        parts.any(|part| part == word.as_bytes())
    };
    assert!(
        SECRETS.iter().all(|word| has(photo, word)),
        "the photo has no place to begin with"
    );
    // The picture itself is as it was.
    assert!(
        sent.starts_with(&[0xff, 0xd8]) && sent.ends_with(&photo[photo.len() / 2..]),
        "Mira gets another photo, in {} bytes",
        sent.len()
    );
    for word in SECRETS {
        assert!(!has(sent, word), "the photo still says {word}");
    }
}

/// From the phone's library to everybody else. `photo.mjs` has made it, held sideways and with
/// a place in it.
pub fn sends_a_photo() {
    let photo = std::fs::read(given("AULORA_PHOTO")).expect("prove.sh has made a photo");
    let own = once("The view from the hut");
    let app = open(LAKE);
    app.element(Kind::Area, "Message").tap();
    app.types(&own);
    if !leaves_out("photo") {
        app.element(Kind::Button, "Add files").tap();
        app.element(Kind::Button, "Photos").tap();
        app.own_photo().touch();
        // The word for it differs between versions of iOS.
        let [add, done] = ["Add", "Done"].map(|name| app.element(Kind::Button, name));
        until("the photo can be taken", || {
            add.is_enabled() || done.is_enabled()
        });
        let take = if add.is_there() { add } else { done };
        take.tap();
    }
    let send = app.element(Kind::Button, "Send");
    until("the message can be sent", || send.is_enabled());
    send.tap();
    // What it is follows once the server has said so.
    let row = app.like(Kind::Row, &format!("*: {own}. *, Picture, *"));
    row.wait();

    let args = r#"{"channel": "@lake", "from": {"type": "newest"}, "limit": 1}"#;
    let newest = asks("mira", "chat.history", args);
    let mut sent = fetches("mira", after(&newest, r#""attachments":[""#));
    if leaves_out("cleaning") {
        sent.clone_from(&photo);
    }
    is_without_place(&photo, &sent);

    row.tap();
    let picture = opened(&app);
    // The camera was held sideways, and says so beside the place. Only the place may go.
    assert!(
        picture.height > picture.width,
        "the photo lies on its side: {picture:?}"
    );
}

/// The size of the photo that somebody has just opened, once it is there.
fn opened(app: &App) -> NSSize {
    let picture = app.element(Kind::Image, "Picture");
    until("the photo is there", || {
        picture.is_there() && picture.frame().size.height > 0.
    });
    picture.frame().size
}

/// To a message far up, and back to what was found. The phone offers the same words again.
pub fn searches() {
    const LATER: usize = 30;
    let words = once("Kestrel").replace(' ', "");
    let said = format!("{words} is where the ford is");
    says("marks", &said);
    for at in 1..=LATER {
        says("marks", &format!("Mark {at} is on the left"));
    }
    let app = open(MARKS);
    go_back(&app);
    app.element(Kind::Button, "Search").tap();
    let field = app.element(Kind::Search, "Search messages");
    field.tap();
    app.types(&words);
    let found = app.begins(Kind::Row, &format!("{MIRA} · {MARKS}, {said}"));
    found.tap();
    app.element(Kind::Area, "Message").wait();
    let list = app.element(Kind::List, "Messages");
    let there = app.contains(Kind::Row, &format!(": {said}"));
    until("the message is in view", || there.is_seen_in(&list, true));
    let last = app.contains(Kind::Row, &format!("Mark {LATER} is"));
    assert!(
        !last.is_seen_in(&list, false),
        "all of it is in view, so this shows nothing"
    );

    way_back(&app).tap();
    found.wait();
    assert_eq!(field.text(), words, "the search has other words now");
    app.element(Kind::Button, "Clear text").tap();
    app.element(Kind::Row, &words).tap();
    until("the earlier words are in the field", || {
        field.text() == words
    });
    found.wait();
}

/// This server has no calls, so nobody can come into one, and there is no page before it. The
/// button tells why, without taking away what someone writes.
pub fn explains_calls() {
    let app = open(FIRE);
    let field = app.element(Kind::Area, "Message");
    field.tap();
    app.types(&once("On our way"));
    let written = field.text();
    if !leaves_out("call") {
        app.element(Kind::Button, "Call").tap();
    }
    app.begins(Kind::Text, "Calls aren").wait();
    assert_eq!(field.text(), written, "the words in the field are others");
    let join = app.element(Kind::Button, "Join");
    assert!(!join.is_there(), "there is a way into a call");
}

/// Only with the largest letters, which `prove.sh` chooses. The bar has one height, so its title
/// doesn't grow, but the two buttons beside it must leave it its place. In a conversation the
/// field needs the whole width, also while someone writes. The pictures are for people, because
/// nothing here can tell whether a screen is easy to read.
pub fn keeps_the_title() {
    /// Higher than a row with one line in the usual letters, in points.
    const LARGE: f64 = 60.;
    let keep = |screen: &str| photograph(&format!("{}-{screen}.png", given("AULORA_PICTURES")));
    let app = lists();
    let row = app.begins(Kind::Row, "For you").frame().size.height;
    assert!(row > LARGE, "a row of {row} points has the usual letters");
    keep("large-lists");
    app.begins(Kind::Row, MIRA).tap();
    let call = app.element(Kind::Button, "Call");
    call.wait();
    let title = app.begins(Kind::Text, MIRA);
    title.wait();
    keep("large-title");
    let place = title.frame();
    let end = place.origin.x + place.size.width;
    for button in [call, app.element(Kind::Button, "More")] {
        let begin = button.frame().origin.x;
        assert!(
            end <= begin,
            "the title ends at {end}, and a button begins at {begin}"
        );
    }
    // What the name takes in the bar's letters, and a little less.
    assert!(place.size.width > 80., "the title is cut off: {place:?}");
    go_back(&app);
    app.begins(Kind::Row, CHANNEL).tap();
    app.contains(Kind::Row, FIRST).wait();
    keep("large-conversation");
    let field = app.element(Kind::Area, "Message");
    let send = app.element(Kind::Button, "Send");
    let (place, below) = (field.frame(), send.frame());
    // Most words fit in one line then.
    assert!(place.size.width > 250., "the field is narrow: {place:?}");
    assert!(
        below.origin.y >= place.origin.y + place.size.height,
        "Send isn't under the field: {place:?}, {below:?}"
    );
    app.contains(Kind::Row, FIRST).tap();
    app.element(Kind::Row, "Reply").wait();
    keep("large-message");
    // Only one screen, to the conversation.
    way_back(&app).tap();
    // More lines than there is room for, over the keyboard.
    let words = once("The way over the ridge is open again, and the hut has room for all of us");
    field.tap();
    app.types(&words);
    keep("large-writing");
    send.tap();
    app.contains(Kind::Row, &words).wait();
}

/// Apple's audit, on each of the screens above.
pub fn everyone_can_use_it() {
    let mut audits = Audits::default();
    let app = open(CHANNEL);
    app.contains(Kind::Row, FIRST).wait();
    audits.look(&app, "conversation");
    app.contains(Kind::Row, FIRST).tap();
    app.element(Kind::Row, "Reply").wait();
    audits.look(&app, "message");
    app.element(Kind::Row, "More emojis…").tap();
    app.element(Kind::Search, "Search emojis").wait();
    audits.look(&app, "emojis");

    let app = open(CHANNEL);
    app.contains(Kind::Row, FIRST).tap();
    app.element(Kind::Row, "Reply").tap();
    // It is still there without the keyboard, which is Apple's.
    app.begins(Kind::Text, "Replying to ").wait();
    go_back(&app);
    app.begins(Kind::Row, CHANNEL).tap();
    app.begins(Kind::Text, "Replying to ").wait();
    audits.look(&app, "answer");
    app.element(Kind::Button, "Cancel").tap();
    go_back(&app);

    app.element(Kind::Button, "Search").tap();
    app.element(Kind::Search, "Search messages").tap();
    // The last key closes the keyboard.
    app.types("october\n");
    app.begins(Kind::Row, &format!("{MIRA} · {CHANNEL}, "))
        .wait();
    audits.look(&app, "search");

    let app = open(FIRE);
    app.element(Kind::Button, "Call").tap();
    app.begins(Kind::Text, "Calls aren").wait();
    audits.look(&app, "no-calls");

    let app = open(VIEWS);
    app.like(Kind::Row, "*, Picture, *").tap();
    opened(&app);
    audits.look(&app, "photo");
    audits.end();
}
