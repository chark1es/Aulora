//! The app itself with the real server, which `device/server/start.sh` starts and fills.
//! `device/server/people.mjs` has the same names.

use std::{
    io::{Read, Write},
    net::TcpStream,
    thread::sleep,
    time::{Duration, Instant},
};

use super::{
    accessibility::{BUTTON, audit},
    ensure,
};
use crate::{
    android,
    phone::{APP, MAIN, Node, Outcome, Phone},
};

pub(super) const SERVER: &str = "localhost:38443";
pub(super) const PASSWORD: &str = "a-long-Fixture-passphrase-1";
/// Someone in the workspace, and someone who isn't yet.
pub(super) const THEO: &str = "theo@example.test";
const NORA: &str = "nora@example.test";

// What the fields are called.
const ADDRESS: &str = "Server address";
const EMAIL: &str = "Email";
const SECRET: &str = "Password";
const INVITE: &str = "Invite link or code";
pub(super) const MESSAGE: &str = "Message";
const SEARCH: &str = "Search messages";
pub(super) const CHANNEL: &str = "north-ridge";
/// Whether she is there stands after her name.
pub(super) const HER_ROW: &str = "Mira Solen, ";
/// Where `device/server/start.sh` puts it, Android calls it that too.
const PHOTO: &str = "aulora-photo.jpg";
/// Where `start.sh` puts it.
const KEPT: &str = "/sdcard/Pictures/aulora-photo.jpg";
/// Where the app saves it, and where it can be picked too.
const SAVED: &str = "/sdcard/Download/aulora-photo.jpg";

pub(super) fn open(phone: &Phone) -> Outcome {
    phone.shell(&format!(
        "am start -W -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -n {MAIN}"
    ))?;
    Ok(())
}

pub(super) fn field(phone: &Phone, hint: &str) -> Outcome<String> {
    let found = phone.until(&format!("field “{hint}”"), 20, || {
        Ok(phone.app()?.into_iter().find(|node| node.hint == hint))
    })?;
    Ok(found.text)
}

/// As after a new install.
pub(super) fn begin(phone: &Phone) -> Outcome {
    phone.use_scripted_keyboard()?;
    phone.shell(&format!("pm clear {APP}"))?;
    open(phone)?;
    field(phone, ADDRESS).map(drop)
}

/// A title can have the same words as the button.
pub(super) fn press_button(phone: &Phone, label: &str) -> Outcome {
    phone.press_system(&format!("button “{label}”"), |node| {
        node.package == APP && node.class == BUTTON && node.enabled && node.label() == label
    })
}

/// Somebody else does something on the server while the app is open: `act.mjs` of the iPhone's
/// checks says who there is and what `args` are, as JSON. Returns what the server returned.
pub(super) fn does(who: &str, command: &str, args: &str) -> Outcome<String> {
    let body = format!(r#"{{"who": "{who}", "command": "{command}", "args": {args}}}"#);
    let length = body.len();
    let ask = || {
        // `start.sh` leads it to the machine that has the emulator.
        let mut line = TcpStream::connect("127.0.0.1:38444")?;
        line.set_read_timeout(Some(Duration::from_secs(20)))?;
        write!(
            line,
            "POST /act HTTP/1.0\r\nContent-Length: {length}\r\n\r\n{body}"
        )?;
        let mut answer = String::new();
        // It ends the connection after its answer, so that is all there is to read.
        line.read_to_string(&mut answer).map(|_| answer)
    };
    let answer = ask().map_err(|error| format!("act.mjs doesn’t answer: {error}"))?;
    let (head, said) = answer
        .split_once("\r\n\r\n")
        .unwrap_or((answer.as_str(), ""));
    ensure!(
        head.split(' ').nth(1) == Some("200"),
        "{who} can’t do {command}: {said}"
    );
    Ok(said.to_owned())
}

/// Presses the row that begins like this. What comes after it can change any moment.
pub(super) fn press_row(phone: &Phone, start: &str) -> Outcome {
    phone.press_system(&format!("row “{start}…”"), |node| {
        node.package == APP && node.clickable && node.label().starts_with(start)
    })
}

pub(super) fn choose(phone: &Phone, address: &str) -> Outcome {
    phone.set_text(ADDRESS, address)?;
    press_button(phone, "Continue")
}

pub(super) fn sign_in(phone: &Phone, email: &str, password: &str) -> Outcome {
    field(phone, EMAIL)?;
    phone.set_text(EMAIL, email)?;
    phone.set_text(SECRET, password)?;
    press_button(phone, "Sign in")
}

pub(super) fn authority(phone: &Phone, what: &str) -> Outcome {
    let answer = phone.shell(&format!("su 0 sh /data/local/tmp/authority.sh {what}"))?;
    ensure!(answer.trim() == "done", "authority.sh {what}: {answer}");
    Ok(())
}

/// The row of the channel, whatever waits in it.
pub(super) fn channel(phone: &Phone) -> Outcome<Node> {
    phone.until("the channel", 20, || {
        let mut nodes = phone.app()?.into_iter();
        Ok(nodes.find(|node| {
            let label = node.label();
            label.starts_with(CHANNEL) && label.ends_with("Huts and maps")
        }))
    })
}

fn open_channel(phone: &Phone) -> Outcome {
    let label = channel(phone)?.label().to_owned();
    phone.press(&label)?;
    field(phone, MESSAGE).map(drop)
}

/// The row of a message, which a screen reader reads as a whole. A space at the end of the text
/// makes no difference, such as the one after a name that was completed.
fn said(phone: &Phone, author: &str, text: &str) -> Outcome<Node> {
    // The time follows. The line that a reply quotes has the name and the text too, but not
    // this.
    let author_and_time = format!("{author}, ");
    phone.until(&format!("“{text}” from {author}"), 20, || {
        let mut nodes = phone.app()?.into_iter();
        Ok(nodes.find(|node| {
            let label = node.label();
            // While it is on its way, more comes after the text.
            label.contains(&author_and_time) && label.trim_end().ends_with(text)
        }))
    })
}

fn send(phone: &Phone, text: &str) -> Outcome {
    phone.set_text(MESSAGE, text)?;
    press_button(phone, "Send")?;
    said(phone, "You", text)?;
    let left = field(phone, MESSAGE)?;
    ensure!(left.is_empty(), "the field still holds “{left}”");
    sending(phone, false)
}

/// Waits until the button beside the field can be pressed, or can't be.
fn sending(phone: &Phone, possible: bool) -> Outcome {
    let word = if possible { "enabled" } else { "disabled" };
    phone.until(&format!("button “Send” that is {word}"), 10, || {
        let mut nodes = phone.app()?.into_iter();
        let button = nodes.find(|node| node.class == BUTTON && node.label() == "Send");
        Ok(button.filter(|button| button.enabled == possible).map(drop))
    })
}

/// A message goes to the server and stays, and so does what isn't sent yet.
pub fn writes(phone: &Phone) -> Outcome {
    const FIRST: &str = "The hut is open until October.";
    const SECOND: &str = "Then I’ll book it";
    const THIRD: &str = "For two nights, @Mira Solen";
    signed_in(phone)?;
    open_channel(phone)?;
    said(phone, "Mira Solen", FIRST)?;
    // There is nothing to send yet, and the button says so.
    sending(phone, false)?;
    phone.set_text(MESSAGE, SECOND)?;
    sending(phone, true)?;
    let room = [("Back", BUTTON), ("Send", BUTTON)];
    audit(phone, "conversation", &room)?;
    send(phone, SECOND)?;

    // Everything that can be done with a message is behind a tap on it.
    let own = said(phone, "You", SECOND)?.label().to_owned();
    phone.press(&own)?;
    audit(
        phone,
        "what to do",
        &[("Reply", BUTTON), ("Delete", BUTTON)],
    )?;
    phone.picture("choices")?;
    phone.press("Reply")?;
    phone.find(&format!("Replying to You: {SECOND}"))?;
    // The last word is a name that isn't finished.
    phone.set_text(MESSAGE, "For two nights, @mir")?;
    phone.press("@Mira Solen, person")?;
    let done = phone.until("the whole name", 10, || {
        Ok(Some(field(phone, MESSAGE)?).filter(|text| text.starts_with(THIRD)))
    })?;
    ensure!(done.trim_end() == THIRD, "the field holds “{done}”");
    phone.picture("reply")?;
    press_button(phone, "Send")?;
    let reply = said(phone, "You", THIRD)?;
    ensure!(
        reply
            .label()
            .contains(&format!("in reply to You: {SECOND}")),
        "the reply is read as “{}”",
        reply.label()
    );
    // What a finger finds in the row is in the menu too, for everyone else.
    phone.press(reply.label())?;
    phone.press("Go to the message it replies to")?;
    field(phone, MESSAGE)?;
    said(phone, "You", SECOND)?;

    // The next process shows it all from its own store, and the draft too.
    phone.set_text(MESSAGE, "And the maps")?;
    phone.settled()?;
    sleep(Duration::from_secs(2));
    phone.shell(&format!("am force-stop {APP}"))?;
    open(phone)?;
    open_channel(phone)?;
    for (author, text) in [("Mira Solen", FIRST), ("You", SECOND), ("You", THIRD)] {
        said(phone, author, text)?;
    }
    phone.until("the draft", 20, || {
        Ok((field(phone, MESSAGE)? == "And the maps").then_some(()))
    })?;

    // The search looks on the phone, and leads back to the message.
    phone.press("Back")?;
    press_button(phone, "Search")?;
    field(phone, SEARCH)?;
    phone.set_text(SEARCH, "october")?;
    let found = phone.find_start(&format!("Mira Solen · {CHANNEL}, {FIRST}, "))?;
    phone.picture("search")?;
    phone.press(found.label())?;
    said(phone, "Mira Solen", FIRST)?;
    field(phone, MESSAGE)?;

    // It offers the same words again, and a tap puts them into the field.
    phone.press("Back")?;
    phone.set_text(SEARCH, "")?;
    phone.press("october")?;
    phone.until("the earlier words in the field", 10, || {
        Ok((field(phone, SEARCH)? == "october").then_some(()))
    })?;
    phone
        .find_start(&format!("Mira Solen · {CHANNEL}, {FIRST}, "))
        .map(drop)
}

/// One emoji out of all, found by its name.
pub fn reacts(phone: &Phone) -> Outcome {
    const FIRST: &str = "The hut is open until October.";
    const EMOJIS: &str = "Search emojis";
    signed_in(phone)?;
    open_channel(phone)?;
    let row = said(phone, "Mira Solen", FIRST)?;
    phone.press(row.label())?;
    phone.press("More emojis…")?;
    field(phone, EMOJIS)?;
    phone.find("Skin tone, none")?;
    audit(phone, "emojis", &[("Back", BUTTON)])?;
    phone.picture("emojis")?;
    phone.set_text(EMOJIS, "rocket")?;
    press_button(phone, "rocket")?;
    let named = phone.until("the reaction in words", 20, || {
        let mut nodes = phone.app()?.into_iter();
        Ok(nodes.find(|node| {
            let label = node.label();
            label.contains(FIRST) && label.contains("rocket 1 reaction, with yours")
        }))
    })?;
    phone.picture("reaction")?;
    ensure!(
        !named.label().contains('🚀'),
        "a screen reader reads the bare sign: “{}”",
        named.label()
    );
    Ok(())
}

/// From Android's own app for files to the server and back. What comes back is what everyone
/// else gets.
pub fn sends_a_photo(phone: &Phone) -> Outcome {
    // `device/server/photo.mjs` writes these into it.
    const SECRETS: [&[u8]; 2] = [b"AuloraTestCamera", b"AuloraTestPlace"];
    let contains = |bytes: &[u8], word: &[u8]| bytes.windows(word.len()).any(|part| part == word);
    let original = phone.shell_bytes(&format!("cat {KEPT}"))?;
    ensure!(
        SECRETS.iter().all(|word| contains(&original, word)),
        "the photo has no place to begin with, in {} bytes",
        original.len()
    );
    phone.shell(&format!("rm -f {SAVED}"))?;

    is_listed(phone)?;
    signed_in(phone)?;
    open_channel(phone)?;
    phone.press("Add files")?;
    pick(phone)?;
    // It needs no words.
    phone.find_start(&format!("{PHOTO} · "))?;
    phone.picture("photo-added")?;
    sending(phone, true)?;
    press_button(phone, "Send")?;
    let row = phone.until("the photo in a message", 60, || {
        let mut nodes = phone.app()?.into_iter();
        Ok(nodes.find(|node| {
            let label = node.label();
            // The time follows once it is sent, and what it is once the server has said so.
            label.contains("You, ") && label.contains(&format!("{PHOTO}, Picture, "))
        }))
    })?;
    phone.picture("photo-sent")?;

    phone.press(row.label())?;
    phone.press(&format!("Open {PHOTO}"))?;
    let picture = phone.until("the photo in large", 30, || {
        let nodes = phone.app()?;
        // The line goes once it is there.
        if nodes.iter().any(|node| node.label() == "Loading…") {
            return Ok(None);
        }
        let mut pictures = nodes.into_iter();
        Ok(pictures.find(|node| node.class == "android.widget.ImageView" && node.label() == PHOTO))
    })?;
    audit(phone, "a photo", &[("Back", BUTTON), ("Save", BUTTON)])?;
    phone.picture("photo-opened")?;
    // The camera was held sideways, and says so beside the place. Only the place may go.
    ensure!(
        picture.bounds.height() > picture.bounds.width(),
        "the photo lies on its side: {:?}",
        picture.bounds
    );

    // The one that was picked can lie there. What is there afterwards has to be the app's.
    phone.shell(&format!("rm -f {SAVED}"))?;
    press_button(phone, "Save")?;
    phone.find("Saved in Downloads.")?;
    let saved = phone.shell_bytes(&format!("cat {SAVED}"))?;
    ensure!(
        saved.starts_with(&[0xff, 0xd8]) && saved.ends_with(&[0xff, 0xd9]),
        "what was saved is no whole photo, in {} bytes",
        saved.len()
    );
    for word in SECRETS {
        ensure!(
            !contains(&saved, word),
            "others get “{}” with the photo",
            String::from_utf8_lossy(word)
        );
    }
    phone.note(&format!(
        "the photo had {} bytes, and {} without its place",
        original.len(),
        saved.len()
    ))
}

/// Android's list of the photos on the phone has this one. `start.sh` waited for that, but only
/// the list as it is now helps.
fn is_listed(phone: &Phone) -> Outcome {
    phone.until("the photo in Android’s list", 30, || {
        let query = "content query --uri content://media/external/images/media \
                     --projection _display_name";
        if phone.shell(query)?.contains(PHOTO) {
            return Ok(Some(()));
        }
        scan(phone, KEPT)?;
        // Older versions.
        phone.shell(&format!(
            "am broadcast -a android.intent.action.MEDIA_SCANNER_SCAN_FILE -d file://{KEPT}"
        ))?;
        sleep(Duration::from_secs(1));
        Ok(None)
    })
}

fn scan(phone: &Phone, file: &str) -> Outcome {
    let how = "content call --method scan_file --uri content://media";
    phone.shell(&format!("{how} --arg {file}")).map(drop)
}

/// Picks the photo as a person does. Which app offers the files, and what stands before it,
/// differs between versions. Their first page has the newest files, but it can stay empty
/// although there are some, and then the menu doesn't offer the pictures either. The folder for
/// downloads is always there, so it goes on to a copy in that one.
fn pick(phone: &Phone) -> Outcome {
    const PATIENCE: Duration = Duration::from_secs(8);
    let is_files = |node: &Node| node.package.contains("documentsui");
    // Since when the page that is open now had time to show it.
    let mut open = None;
    // Since when only our own app is there.
    let mut alone = None;
    phone.until("the photo in Android’s own files", 90, || {
        let nodes = phone.nodes(None)?;
        let find = |wanted: &dyn Fn(&Node) -> bool| nodes.iter().find(|node| wanted(node));
        if let Some(photo) = find(&|node| is_files(node) && node.label() == PHOTO) {
            phone.picture("photo-picked")?;
            return Ok(phone.tap(photo)?.then_some(()));
        }
        let entry = |name: &str| find(&|node| is_files(node) && node.label() == name);
        // The question whether to open the files or the camera. Without a camera there can be
        // only one answer, and then some versions don't ask.
        let answer =
            find(&|node| node.package != APP && !is_files(node) && node.label() == "Files");
        if answer.is_some() || find(&is_files).is_some() {
            alone = None;
        } else if alone.get_or_insert_with(Instant::now).elapsed() > PATIENCE {
            // Whatever was open closed without a photo. A person would try again.
            alone = None;
            phone.press("Add files")?;
        }
        let step = if answer.is_some() {
            answer
        } else if find(&is_files).is_none() {
            None
        } else if entry("Open from").is_some() {
            phone.shell(&format!("cp {KEPT} {SAVED}"))?;
            // Before that, Android looks into the folder itself, and would keep the entry of
            // the scan after the file is gone.
            if android::since(30) {
                scan(phone, SAVED)?;
            }
            open = Some(Instant::now());
            entry("Downloads")
        } else if open.get_or_insert_with(Instant::now).elapsed() < PATIENCE {
            None
        } else {
            entry("Show roots")
        };
        if let Some(step) = step
            && phone.tap(step)?
        {
            sleep(Duration::from_secs(1));
        }
        Ok(None)
    })
}

/// Everything that Theo sees, in the order of the list.
pub(super) fn lists(phone: &Phone) -> Outcome {
    phone.find("Trips")?;
    channel(phone)?;
    // A name comes in a request of its own, and then whether she is there.
    phone.find_start(HER_ROW)?;
    let rows = phone.settled()?;
    // How much is unread stands behind the name.
    let place = |label: &str| rows.iter().position(|row| row.label().starts_with(label));
    ensure!(
        place("Trips") < place(CHANNEL) && place(CHANNEL) < place("Mira Solen"),
        "the list has another order"
    );
    let private = rows.iter().find(|row| row.label().contains("owners-only"));
    ensure!(private.is_none(), "it shows a channel that isn’t theirs");
    Ok(())
}

/// Nothing may reach a server whose certificate isn't good, and the person has to learn
/// what to do about it.
pub fn refuses(phone: &Phone) -> Outcome {
    authority(phone, "remove")?;
    begin(phone)?;
    choose(phone, SERVER)?;
    phone.find_start("This phone doesn’t know who issued the server’s certificate")?;
    let address = field(phone, ADDRESS)?;
    ensure!(address == SERVER, "the field holds “{address}” now");

    // The authority is known now, and the certificate names only `localhost`.
    authority(phone, "install")?;
    begin(phone)?;
    choose(phone, "127.0.0.1:38443")?;
    phone.find_start("The server’s certificate is for another address")?;
    choose(phone, SERVER)?;
    field(phone, EMAIL).map(drop)
}

/// Afterwards, how long Android took to judge the certificates, for the report.
pub fn signs_in(phone: &Phone) -> Outcome {
    authority(phone, "install")?;
    begin(phone)?;
    choose(phone, SERVER)?;
    sign_in(phone, THEO, "not-the-passphrase-1")?;
    phone.find("The email or password is wrong.")?;
    ensure!(field(phone, EMAIL)? == THEO, "the address is gone");
    sign_in(phone, THEO, PASSWORD)?;
    phone.find("Ridgeline")?;
    lists(phone)?;
    phone.picture("lists")?;

    // It comes back by itself, from what Android's key store sealed.
    let before = phone.pid(APP)?;
    phone.shell(&format!("am force-stop {APP}"))?;
    open(phone)?;
    lists(phone)?;
    ensure!(phone.pid(APP)? != before, "it wasn’t a new process");

    let counters = phone.counters_of(MAIN)?;
    let (checks, micros) = (counters["cert_checks"], counters["cert_micros"]);
    ensure!(checks > 0, "nobody looked at the server’s certificate");
    ensure!(
        counters["cert_elsewhere"] == 0,
        "a certificate was judged outside the network thread"
    );
    phone.note(&format!(
        "Android judged {checks} certificates in {} µs each",
        micros / checks
    ))
}

/// Without Wi-Fi and mobile data Android says that there is no network. The server would still be
/// in reach, and the app would find it again within a second, so the phone refuses that too.
fn network(phone: &Phone, is_there: bool) -> Outcome {
    let (word, what) = if is_there {
        ("enable", "back")
    } else {
        ("disable", "away")
    };
    let commands = [
        format!("su 0 sh /data/local/tmp/reach.sh {what}"),
        format!("svc wifi {word}"),
        format!("svc data {word}"),
    ];
    // All of them, whatever becomes of the others, so that as much as possible comes back.
    let [reach, wifi, data] = commands.map(|command| phone.shell(&command));
    let answer = reach?;
    ensure!(answer.trim() == "done", "reach.sh {what}: {answer}");
    wifi.and(data).map(drop)
}

/// The app says so for as long as it lasts, and not only for a moment.
fn stays_offline(phone: &Phone) -> Outcome {
    phone.find_start("Offline. ")?;
    for _ in 0..10 {
        sleep(Duration::from_millis(500));
        // It tries again meanwhile, and says that too.
        let nodes = phone.app()?;
        ensure!(
            nodes.iter().any(is_away),
            "it says nothing of the network any more, which isn’t there"
        );
    }
    phone.find_start("Offline. ").map(drop)
}

fn is_away(node: &Node) -> bool {
    let label = node.label();
    label.starts_with("Offline") || label.starts_with("Connecting")
}

/// The person sees that nothing is current, and that it goes on by itself.
pub fn reconnects(phone: &Phone) -> Outcome {
    signed_in(phone)?;
    let offline = network(phone, false).and_then(|()| stays_offline(phone));
    // Also after a failure, because the next checks need it.
    let back = network(phone, true);
    offline?;
    back?;
    phone.until("end of the word Offline", 60, || {
        let still = phone.app()?.iter().any(is_away);
        Ok((!still).then_some(()))
    })?;
    lists(phone)
}

pub(super) fn signed_in(phone: &Phone) -> Outcome {
    authority(phone, "install")?;
    begin(phone)?;
    choose(phone, SERVER)?;
    sign_in(phone, THEO, PASSWORD)?;
    lists(phone)
}

/// Two buttons stand beside the title. With letters twice as large they would push it out, so
/// they go below it.
pub fn keeps_the_title(phone: &Phone) -> Outcome {
    signed_in(phone)?;
    let before = phone.find("Mira Solen")?.bounds.height();
    phone.shell("settings put system font_scale 2.0")?;
    // Android builds the screen anew for it, and a press on the old one would be lost.
    phone.until("her name in larger letters", 15, || {
        let mut nodes = phone.app()?.into_iter();
        let name = nodes.find(|node| node.label() == "Mira Solen");
        Ok(name.filter(|name| name.bounds.height() > before))
    })?;
    press_row(phone, HER_ROW)?;
    field(phone, MESSAGE)?;
    // Only then the buttons are there.
    phone.find("Call")?;
    // "Send" can only be pressed then.
    phone.set_text(MESSAGE, "On my way")?;
    sending(phone, true)?;
    audit(phone, "large text", &[("Call", BUTTON), ("More", BUTTON)])?;
    // Only the picture needs that.
    let _ = phone.uncovered("Mira Solen");
    phone.picture("large-title")?;
    let nodes = phone.app()?;
    let window = nodes.first().ok_or("the app shows nothing")?.bounds;
    let title = nodes.iter().find(|node| node.heading);
    let title = title.ok_or("the conversation has no title")?;
    let buttons = nodes.iter().filter(|node| node.class == BUTTON);
    let places = buttons.map(|node| (node.label(), node.bounds));
    let places: Vec<_> = places.collect();
    ensure!(
        title.bounds.width() * 5 >= window.width() * 2,
        "“{}” has only {} of {} pixels, beside {places:?}",
        title.label(),
        title.bounds.width(),
        window.width()
    );
    Ok(())
}

/// This server has no calls, so nobody can come into one here. The button is there once the
/// server has said so, and a press on it tells why, without taking away what someone writes.
pub fn explains_calls(phone: &Phone) -> Outcome {
    const WORDS: &str = "On my way";
    signed_in(phone)?;
    press_row(phone, HER_ROW)?;
    field(phone, MESSAGE)?;
    phone.set_text(MESSAGE, WORDS)?;
    press_button(phone, "Call")?;
    phone.find_start("Calls aren")?;
    let left = field(phone, MESSAGE)?;
    ensure!(left == WORDS, "the field holds “{left}” now");
    let held = phone.counters_of(MAIN)?["call"];
    ensure!(
        held == 0,
        "the app keeps the sound for a call that isn’t there"
    );
    phone.set_text(MESSAGE, "")
}

/// Nothing of the account is left, also in the next process.
pub fn signs_out(phone: &Phone) -> Outcome {
    signed_in(phone)?;
    press_button(phone, "Account")?;
    phone.press("Devices, Where you’re signed in, and what gets notices")?;
    phone.until("this phone in the list of devices", 20, || {
        let nodes = phone.app()?;
        let found = nodes.iter().any(|n| n.label().ends_with(", This phone"));
        Ok(found.then_some(()))
    })?;
    phone.press("Back")?;
    phone.settled()?;
    // Whoever looks for the end of their account finds a question first.
    phone.press("Delete account, For good, with everything that is only yours")?;
    phone.find("Delete your account?")?;
    phone.picture("delete-account")?;
    press_button(phone, "Cancel")?;
    phone.settled()?;
    // What others made is listed there too, with the words of each licence.
    phone.press("Licences, What others made that is in this app")?;
    let first = phone.find_start("androidx.activity:activity, ")?;
    phone.press(first.label())?;
    phone.find_start("About the text, This package names its licence and brings no text")?;
    phone.picture("licence")?;
    for _ in 0..2 {
        phone.press("Back")?;
        phone.settled()?;
    }
    press_button(phone, "Sign out")?;
    phone.find("Sign out of Ridgeline?")?;
    press_button(phone, "Sign out")?;
    field(phone, ADDRESS)?;
    phone.shell(&format!("am force-stop {APP}"))?;
    open(phone)?;
    field(phone, ADDRESS)?;
    ensure!(!phone.shows("Ridgeline")?, "the workspace is still there");
    Ok(())
}

pub fn joins(phone: &Phone) -> Outcome {
    authority(phone, "install")?;
    begin(phone)?;
    choose(phone, SERVER)?;
    sign_in(phone, NORA, PASSWORD)?;
    phone.find("Join Ridgeline")?;
    phone.set_text(INVITE, "NOT-AN-INVITE")?;
    press_button(phone, "Join with an invite")?;
    phone.find("There's no invite with that code.")?;
    // As someone pastes it from a message.
    phone.set_text(INVITE, "https://localhost:38443/invite/huts-2026")?;
    press_button(phone, "Join with an invite")?;
    // The lists come by themselves, on the connection that is there.
    channel(phone)?;
    phone.find("Ridgeline")?;
    Ok(())
}
