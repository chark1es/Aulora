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
    ensure, leaves_out,
};
use crate::{
    android,
    phone::{ACTION_SCROLL_FORWARD, APP, Frame, MAIN, Node, Outcome, Phone, Typist},
};

pub(super) const SERVER: &str = "localhost:38443";
pub(super) const PASSWORD: &str = "a-long-Fixture-passphrase-1";
/// Someone in the workspace, and someone who isn't yet.
pub(super) const THEO: &str = "theo@example.test";
const NORA: &str = "nora@example.test";
const MIRA: &str = "owner@example.test";

// What the fields are called.
const ADDRESS: &str = "Server address";
const EMAIL: &str = "Email";
const SECRET: &str = "Password";
const INVITE: &str = "Invite link or code";
pub(super) const MESSAGE: &str = "Message";
const SEARCH: &str = "Search messages";
/// Where `act.mjs` listens.
const ACT: u16 = 38444;
pub(super) const CHANNEL: &str = "north-ridge";
/// Whether she is there stands after her name.
pub(super) const HER_ROW: &str = "Mira Solen, ";
/// Where `device/server/start.sh` puts it, Android calls it that too.
pub(super) const PHOTO: &str = "aulora-photo.jpg";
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
    phone.clear()?;
    open(phone)?;
    field(phone, ADDRESS).map(drop)
}

/// A link that starts the app comes another way than one that finds it open. Neither goes on by
/// itself.
pub fn follows_links(phone: &Phone) -> Outcome {
    begin(phone)?;
    phone.shell(&format!("am force-stop {APP}"))?;
    for (how, server) in [("starts", "one.example.org"), ("finds", "two.example.org")] {
        // The name at the end only says for whom it is. The app's own filter has to take it.
        phone.shell(&format!(
            "am start -W -a android.intent.action.VIEW -c android.intent.category.BROWSABLE \
             -d aulora://connect?server={server} {APP}"
        ))?;
        let wanted = format!("https://{server}");
        phone.until(
            &format!("{wanted}, from a link that {how} the app"),
            20,
            || {
                let nodes = phone.app()?;
                let is_there = nodes
                    .iter()
                    .any(|node| node.hint == ADDRESS && node.text == wanted);
                Ok(is_there.then_some(()))
            },
        )?;
        phone.find_start("Enter the address")?;
    }
    Ok(())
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
    if leaves_out(command) {
        return Ok("null".into());
    }
    let body = format!(r#"{{"who": "{who}", "command": "{command}", "args": {args}}}"#);
    let (status, said) = http(ACT, "POST /act", &body)?;
    ensure!(status == "200", "{who} can’t do {command}: {said}");
    Ok(said)
}

/// The same for a question, which changes nothing.
pub(super) fn asks(who: &str, query: &str, args: &str) -> Outcome<String> {
    let body = format!(r#"{{"who": "{who}", "query": "{query}", "args": {args}}}"#);
    let (status, said) = http(ACT, "POST /act", &body)?;
    ensure!(status == "200", "{who} can’t ask for {query}: {said}");
    Ok(said)
}

/// Asks something on the machine that has the emulator, where `start.sh` leads this port. Returns
/// the status and what it said.
pub(super) fn http(port: u16, what: &str, body: &str) -> Outcome<(String, String)> {
    let length = body.len();
    let ask = || {
        let mut line = TcpStream::connect(("127.0.0.1", port))?;
        line.set_read_timeout(Some(Duration::from_secs(20)))?;
        write!(
            line,
            "{what} HTTP/1.0\r\nContent-Length: {length}\r\n\r\n{body}"
        )?;
        let mut answer = String::new();
        // It ends the connection after its answer, so that is all there is to read.
        line.read_to_string(&mut answer).map(|_| answer)
    };
    let answer =
        ask().map_err(|error| format!("nothing answers to “{what}” at {port}: {error}"))?;
    let (head, said) = answer
        .split_once("\r\n\r\n")
        .unwrap_or((answer.as_str(), ""));
    let status = head.split(' ').nth(1).unwrap_or_default();
    Ok((status.to_owned(), said.to_owned()))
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

/// A finger that goes across the messages leads to the members, and going back to the messages.
pub fn leads_to_members(phone: &Phone) -> Outcome {
    signed_in(phone)?;
    open_channel(phone)?;
    if !leaves_out("swipe") {
        let list = phone.list()?.bounds;
        let (from, to) = (list.width() * 4 / 5, list.width() / 5);
        let (_, middle) = list.center();
        phone.shell(&format!("input swipe {from} {middle} {to} {middle} 200"))?;
    }
    phone.find("Members")?;
    phone.find_start("Mira Solen")?;
    phone.press("Back")?;
    field(phone, MESSAGE).map(drop)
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
    unsave(phone, PHOTO)?;

    is_listed(phone)?;
    signed_in(phone)?;
    open_channel(phone)?;
    phone.press("Add files")?;
    pick(phone, "Add files")?;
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

    saves_clean(phone, PHOTO)
}

/// The keyboard has a photo that says where it was taken, and lets the app read it only for this.
pub fn sends_from_the_keyboard(phone: &Phone) -> Outcome {
    const NAME: &str = "aulora-keyboard.jpg";
    phone.use_scripted_keyboard()?;
    signed_in(phone)?;
    open_channel(phone)?;
    // It is there once files can be added.
    phone.find("Add files")?;
    phone.touch(MESSAGE)?;
    let keyboard = phone.connect()?;
    phone.until("a field that takes pictures", 10, || {
        Ok(phone.wants_pictures()?.then_some(()))
    })?;
    let photo = phone.shell_bytes(&format!("cat {KEPT}"))?;
    ensure!(
        keyboard.picture(NAME, &photo)?,
        "the field refused the picture"
    );
    phone.find_start(&format!("{NAME} · "))?;
    sending(phone, true)?;
    press_button(phone, "Send")?;
    let row = phone.until("the picture in a message", 60, || {
        let mut nodes = phone.app()?.into_iter();
        Ok(nodes.find(|node| {
            let label = node.label();
            label.contains("You, ") && label.contains(&format!("{NAME}, Picture, "))
        }))
    })?;
    phone.press(row.label())?;
    phone.press(&format!("Open {NAME}"))?;
    phone.until("the picture in large", 30, || {
        let nodes = phone.app()?;
        Ok((!nodes.iter().any(|node| node.label() == "Loading…")).then_some(()))
    })?;
    saves_clean(phone, NAME)
}

/// Takes a file out of Downloads again. Before Android 11 the system keeps its entry, and would
/// still offer it for picking.
pub(super) fn unsave(phone: &Phone, name: &str) -> Outcome {
    phone.shell(&format!("rm -f /sdcard/Download/{name}"))?;
    phone
        .shell(&format!(
            "content delete --uri content://media/external/file \
             --where _data='/storage/emulated/0/Download/{name}'"
        ))
        .map(drop)
}

/// Saves the photo that is open. What others get says nothing of its place.
pub(super) fn saves_clean(phone: &Phone, name: &str) -> Outcome {
    let saved_as = format!("/sdcard/Download/{name}");
    // `device/server/photo.mjs` writes these into it.
    const SECRETS: [&[u8]; 2] = [b"AuloraTestCamera", b"AuloraTestPlace"];
    let contains = |bytes: &[u8], word: &[u8]| bytes.windows(word.len()).any(|part| part == word);
    let original = phone.shell_bytes(&format!("cat {KEPT}"))?;
    ensure!(
        SECRETS.iter().all(|word| contains(&original, word)),
        "the photo has no place to begin with, in {} bytes",
        original.len()
    );
    // The one that was picked can lie there. What is there afterwards has to be the app's.
    unsave(phone, name)?;
    press_button(phone, "Save")?;
    phone.find("Saved in Downloads.")?;
    let saved = phone.shell_bytes(&format!("cat {saved_as}"))?;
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
    // It has the name of the original, and the next check could pick it instead. There would be
    // nothing to ask about it.
    unsave(phone, name)?;
    phone.note(&format!(
        "the photo had {} bytes, and {} without its place",
        original.len(),
        saved.len()
    ))
}

/// Android's list of the photos on the phone has this one. `start.sh` waited for that, but only
/// the list as it is now helps.
pub(super) fn is_listed(phone: &Phone) -> Outcome {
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
/// downloads is always there, so it goes on to a copy in that one. `again` is the button that
/// opened it.
pub(super) fn pick(phone: &Phone, again: &str) -> Outcome {
    const PATIENCE: Duration = Duration::from_secs(8);
    let is_files = |node: &Node| node.package.contains("documentsui");
    // Since when the page that is open now had time to show it.
    let mut open = None;
    // Since when only our own app is there.
    let mut alone = None;
    phone.until("the photo in Android’s own files", 90, || {
        let nodes = phone.nodes(None)?;
        let find = |wanted: &dyn Fn(&Node) -> bool| nodes.iter().find(|node| wanted(node));
        let entry = |name: &str| find(&|node| is_files(node) && node.label() == name);
        if let Some(photo) = entry(PHOTO) {
            if entry("Open from").is_some() {
                // The menu lies on it, and would get the tap. One beside the menu closes it.
                let right = nodes
                    .iter()
                    .map(|node| node.bounds.right)
                    .max()
                    .unwrap_or(0);
                let (x, y) = (right * 9 / 10, photo.bounds.center().1);
                phone.shell(&format!("input tap {x} {y}"))?;
                sleep(Duration::from_secs(1));
                return Ok(None);
            }
            phone.picture("photo-picked")?;
            return Ok(phone.tap(photo)?.then_some(()));
        }
        // The question whether to open the files or the camera. Without a camera there can be
        // only one answer, and then some versions don't ask.
        let answer =
            find(&|node| node.package != APP && !is_files(node) && node.label() == "Files");
        if answer.is_some() || find(&is_files).is_some() {
            alone = None;
        } else if alone.get_or_insert_with(Instant::now).elapsed() > PATIENCE {
            // Whatever was open closed without a photo. A person would try again.
            alone = None;
            phone.press(again)?;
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
pub(super) fn network(phone: &Phone, is_there: bool) -> Outcome {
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
        if name.is_none() {
            // Fewer rows fit on the screen now.
            phone.act(Some(APP), Node::is_list, ACTION_SCROLL_FORWARD, None)?;
        }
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

const TITLE: &str = "Title";
const TEXT: &str = "Text, with Markdown";

/// Theo makes a note, which opens in its text with the keyboard.
fn makes_a_note(phone: &Phone, name: &str) -> Outcome {
    /// See, make, change and delete notes: bits of `Permission` in `aulora-api`.
    const RIGHTS: u64 = 0b1111 << 34;
    // `sections.mjs` only lets him read them.
    let rights = format!(r#"{{"role": "@notes", "permissions": "{RIGHTS}"}}"#);
    does("mira", "access.set_role_permissions", &rights)?;
    signed_in(phone)?;
    let row = phone.find_start("Notes")?;
    phone.press(row.label())?;
    press_button(phone, "New note")?;
    field(phone, TITLE)?;
    phone.set_text(TITLE, name)?;
    press_button(phone, "Create")?;
    let text = phone.until("the text of the note", 20, || {
        Ok(phone.app()?.into_iter().find(|node| node.hint == TEXT))
    })?;
    ensure!(text.text.is_empty(), "a new note has “{}” in it", text.text);
    let title = field(phone, TITLE)?;
    ensure!(title == name, "the note is called “{title}”");
    phone.until("the cursor in the text", 10, || {
        let mut nodes = phone.app()?.into_iter();
        Ok(nodes
            .find(|node| node.hint == TEXT && node.focused)
            .map(drop))
    })
}

/// Someone makes a note and writes in it: the first screen with fields that others can change
/// too. What they typed stays through a rotation, and gets a mark for Markdown where the cursor
/// is.
pub fn writes_a_note(phone: &Phone) -> Outcome {
    makes_a_note(phone, "Name of the note")?;
    let buttons = [("Back", BUTTON), ("Undo", BUTTON), ("Bold", BUTTON)];
    audit(phone, "a page", &buttons)?;
    phone.picture("note-written")?;

    let keyboard = phone.connect()?;
    keyboard.commit("Bring ")?;
    // The marks are one step, and the words before them another.
    press_button(phone, "Bold")?;
    holds(phone, TEXT, "Bring ****")?;
    press_button(phone, "Undo")?;
    holds(phone, TEXT, "Bring ")?;
    press_button(phone, "Redo")?;
    holds(phone, TEXT, "Bring ****")?;
    press_button(phone, "Undo")?;
    holds(phone, TEXT, "Bring ")?;
    // Between the marks.
    press_button(phone, "Bold")?;
    keyboard.commit("maps")?;
    holds(phone, TEXT, "Bring **maps**")?;
    phone.rotate(1)?;
    holds(phone, TEXT, "Bring **maps**")?;
    phone.rotate(0)?;
    holds(phone, TEXT, "Bring **maps**")?;
    phone.find("Saved")?;

    // The same words as rows, without the marks.
    press_button(phone, "Done")?;
    phone.find("Bring maps")?;
    phone.picture("note-read")
}

/// How much longer a letter may take in a long note than in a short one: one frame at 60 pictures
/// a second.
const FRAME: f64 = 1000. / 60.;

/// The short note and the long one take turns so often, and the best of each counts. A machine that is
/// slow for a moment is slow for one of them, and what the app does for each letter is always there.
const ROUNDS: usize = 3;

/// So many letters are typed each time.
const LETTERS: &str = "along the ridge and down along the ridge and down along the ridge and down along the ridge and down ";

/// What a letter takes, in milliseconds.
struct Letter {
    /// From the keyboard until the app answers it again. That is what a test can see. Android lets
    /// nothing in between a change and the picture of it, so the wait for the next picture is in it.
    whole: f64,
    /// Asking the app something when it has nothing to do: what is between this and the app.
    way: f64,
    /// What the app itself does for it.
    own: f64,
    /// How many pictures there are for one, and what each takes.
    pictures: f64,
    each: Frame,
}

impl Letter {
    fn measure(phone: &Phone, keyboard: &Typist) -> Outcome<Self> {
        let count = LETTERS.len() as f64;
        let millis = |begun: Instant| begun.elapsed().as_secs_f64() * 1000. / count;
        let begun = Instant::now();
        for _ in 0..LETTERS.len() {
            keyboard.waits()?;
        }
        let way = millis(begun);
        let before = phone.counters_of(MAIN)?["work_micros"];
        phone.forget_frames()?;
        let begun = Instant::now();
        for letter in LETTERS.chars() {
            keyboard.commit(letter.encode_utf8(&mut [0; 4]))?;
            keyboard.waits()?;
        }
        let whole = millis(begun);
        let frames = phone.frames()?;
        let micros = phone.counters_of(MAIN)?["work_micros"].saturating_sub(before);
        let all = frames.len() as f64;
        let mean = |part: fn(&Frame) -> f64| frames.iter().map(part).sum::<f64>() / all;
        Ok(Self {
            whole,
            way,
            own: micros as f64 / 1000. / count,
            pictures: all / count,
            each: Frame {
                layout: mean(|frame| frame.layout),
                record: mean(|frame| frame.record),
                draw: mean(|frame| frame.draw),
            },
        })
    }

    /// What keeps the app's main thread busy for it. The drawing has a thread of its own, and while
    /// that is slow, the whole time wouldn't show this.
    fn busy(&self) -> f64 {
        self.own + self.pictures * (self.each.layout + self.each.record)
    }

    fn say(&self, phone: &Phone, place: &str) -> Outcome {
        let Self {
            whole,
            way,
            own,
            pictures,
            each,
        } = self;
        phone.note(&format!(
            "a letter in {place}: {whole:.1} ms, of which {way:.1} there and back and {own:.1} in \
             the app. {pictures:.2} pictures, each {:.1} layout, {:.1} recording, {:.1} drawing",
            each.layout, each.record, each.draw
        ))
    }
}

/// Puts this text into the note in place of all that is there, with the cursor at its end.
fn replaces(phone: &Phone, keyboard: &Typist, text: &str) -> Outcome {
    let end = field(phone, TEXT)?.encode_utf16().count();
    let end = i32::try_from(end).map_err(|_| "no note is that long")?;
    keyboard.select(0, end)?;
    keyboard.commit(text)?;
    keyboard.waits()?;
    phone.until("the other text in the field", 20, || {
        Ok((field(phone, TEXT)?.len() == text.len()).then_some(()))
    })?;
    // It is saved after a pause, which would be in the time otherwise. What stands there now can
    // still be about the letters before.
    sleep(Duration::from_secs(3));
    // In view, though the text can fill more than the screen.
    phone.find("Saved").map(drop)
}

/// Fails if letters take a frame longer in a note of 500 paragraphs than in one of a few words, as a
/// whole or on the app's main thread. The time between this and the app is in both. The log says
/// what a letter is made of.
pub fn types_in_a_long_note(phone: &Phone) -> Outcome {
    type Part = fn(&Letter) -> f64;
    const FEW: &str = "The way over the ridge. ";
    makes_a_note(phone, "The whole tour")?;
    let keyboard = phone.connect()?;
    // The first letters load what the next ones need.
    Letter::measure(phone, &keyboard)?;
    let many = "\n\nFrom the hut along the ridge, and down to the lake before noon.".repeat(500);
    let (mut short, mut long) = (vec![], vec![]);
    for round in 0..ROUNDS {
        replaces(phone, &keyboard, FEW)?;
        let letter = Letter::measure(phone, &keyboard)?;
        letter.say(phone, "a few words")?;
        ensure!(letter.own > 0., "the app counts nothing that it does");
        short.push(letter);
        replaces(phone, &keyboard, &many)?;
        if round == 0 {
            phone.picture("note-long")?;
        }
        let letter = Letter::measure(phone, &keyboard)?;
        letter.say(phone, "500 paragraphs")?;
        long.push(letter);
    }
    let parts: [(&str, Part); 2] = [
        ("", |letter| letter.whole),
        (" of the app’s main thread", Letter::busy),
    ];
    for (whose, part) in parts {
        let best = |all: &[Letter]| all.iter().map(part).fold(f64::INFINITY, f64::min);
        let more = best(&long) - best(&short);
        ensure!(
            more < FRAME,
            "a letter takes {more:.1} ms{whose} more in a long note"
        );
    }
    Ok(())
}

fn holds(phone: &Phone, hint: &str, wanted: &str) -> Outcome {
    let mut last = String::new();
    let found = phone.until("text in the field", 10, || {
        last = field(phone, hint)?;
        Ok((last == wanted).then_some(()))
    });
    found.map_err(|_| format!("“{hint}” holds “{last}”, not “{wanted}”"))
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

/// The last rows of a page can be below what is in view.
fn to_the_end(phone: &Phone) -> Outcome {
    phone.settled()?;
    let count = phone.app()?.iter().find_map(|node| node.rows);
    phone.scroll_to(count.ok_or("there is no list")? - 1)
}

/// How many colors the picture of the app has in Android's list of open apps. The app is in front
/// again afterwards.
fn in_open_apps(phone: &Phone, name: &str) -> Outcome<usize> {
    phone.shell("input keyevent KEYCODE_HOME")?;
    sleep(Duration::from_secs(2));
    phone.shell("input keyevent KEYCODE_APP_SWITCH")?;
    sleep(Duration::from_secs(3));
    phone.picture(name)?;
    let colors = phone.colors()?;
    phone.shell("input keyevent KEYCODE_HOME")?;
    sleep(Duration::from_secs(1));
    open(phone)?;
    to_the_end(phone)?;
    Ok(colors)
}

/// Android's list of open apps shows nothing of the page, and in the app itself somebody can
/// still take a picture of it.
pub fn hides_itself(phone: &Phone) -> Outcome {
    const HIDING: &str = "Hide Aulora in the app switcher";
    /// A page with words has at least so many colors.
    const WORDS: usize = 8;
    signed_in(phone)?;
    press_button(phone, "Account")?;
    to_the_end(phone)?;
    let shown = in_open_apps(phone, "open-apps-shown")?;
    ensure!(
        shown >= WORDS,
        "the list of open apps has no page to begin with, only {shown} colors"
    );
    let turn = || phone.press(phone.find_start(HIDING)?.label());
    if !leaves_out("hide") {
        turn()?;
    }
    let hidden = in_open_apps(phone, "open-apps-hidden")?;
    ensure!(
        hidden < WORDS,
        "the list of open apps still shows the page, in {hidden} colors"
    );
    let inside = phone.colors()?;
    ensure!(
        inside >= WORDS,
        "nobody can take a picture in the app itself: it has {inside} colors"
    );
    // As it was, for the other checks.
    turn()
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
    to_the_end(phone)?;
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
    if !leaves_out("sign out") {
        press_button(phone, "Sign out")?;
    }
    field(phone, ADDRESS)?;
    phone.shell(&format!("am force-stop {APP}"))?;
    open(phone)?;
    field(phone, ADDRESS)?;
    ensure!(!phone.shows("Ridgeline")?, "the workspace is still there");
    Ok(())
}

/// `left.sh` of this folder says what the phone has of an account.
fn left(phone: &Phone, what: &str) -> Outcome<Vec<String>> {
    let said = phone.shell(&format!("su 0 sh /data/local/tmp/left.sh {what}"))?;
    Ok(said.lines().map(|line| line.trim().to_owned()).collect())
}

/// The one account that has a store now, beside the `known` one.
fn new_store(phone: &Phone, known: Option<&str>) -> Outcome<String> {
    phone.until("the store of the account", 20, || {
        let names = left(phone, "names")?;
        let mut names = names.into_iter().filter(|name| Some(&**name) != known);
        let found = names.next();
        ensure!(names.next().is_none(), "there are too many stores");
        Ok(found)
    })
}

/// Words that only this phone has, in the open workspace. Ends in its lists.
fn leaves_words(phone: &Phone, words: &str) -> Outcome {
    open_channel(phone)?;
    phone.set_text(MESSAGE, words)?;
    // The phone writes them down a moment later.
    sleep(Duration::from_secs(2));
    phone.press("Back")?;
    channel(phone).map(drop)
}

/// Two people have an account on this phone, with private things of both. One signs out: all of
/// theirs goes, and nothing of the other's.
pub fn signs_out_of_two(phone: &Phone) -> Outcome {
    const ALL: [&str; 4] = ["store", "copies", "drive", "key"];
    signed_in(phone)?;
    leaves_words(phone, "Only Theo has this")?;
    let theo = new_store(phone, None)?;
    // The way to the workspaces, where another one can be added.
    phone.press("Back")?;
    press_button(phone, "Add")?;
    choose(phone, SERVER)?;
    sign_in(phone, MIRA, PASSWORD)?;
    channel(phone)?;
    leaves_words(phone, "Only Mira has this")?;
    let mira = new_store(phone, Some(&theo))?;
    for name in [&theo, &mira] {
        left(phone, &format!("plant {name}"))?;
        // Whatever this doesn't see now, it wouldn't miss later either.
        let there = left(phone, &format!("of {name}"))?;
        ensure!(there == ALL, "at first there is only {there:?}");
    }

    press_button(phone, "Switch")?;
    // Theirs is the first, because it was there before.
    press_row(phone, "Ridgeline")?;
    channel(phone)?;
    press_button(phone, "Account")?;
    phone.find("Devices, Where you’re signed in, and what gets notices")?;
    if !leaves_out("sign out of one") {
        press_button(phone, "Sign out")?;
        phone.find("Sign out of Ridgeline?")?;
        press_button(phone, "Sign out")?;
    }
    // All of it goes while the app runs, and not only at the next start.
    let start = Instant::now();
    loop {
        let there = left(phone, &format!("of {theo}"))?;
        if there.is_empty() {
            break;
        }
        ensure!(
            start.elapsed() < Duration::from_secs(20),
            "after signing out there still is {there:?}"
        );
        sleep(Duration::from_millis(500));
    }
    let there = left(phone, &format!("of {mira}"))?;
    ensure!(there == ALL, "of the other account there is only {there:?}");
    // Each thing alone would have been noticed.
    for thing in ["store", "copies", "drive"] {
        left(phone, &format!("plant {theo} {thing}"))?;
        let there = left(phone, &format!("of {theo}"))?;
        ensure!(there == [thing], "{thing} looks like {there:?}");
        left(phone, &format!("take {theo} {thing}"))?;
    }

    // The other one goes on in the next process, with their words.
    phone.shell(&format!("am force-stop {APP}"))?;
    open(phone)?;
    phone.until("the lists of the other account", 30, || {
        let nodes = phone.app()?;
        if nodes.iter().any(|node| node.label().starts_with(CHANNEL)) {
            return Ok(Some(()));
        }
        if nodes
            .iter()
            .any(|node| node.clickable && node.label().starts_with("Ridgeline"))
        {
            press_row(phone, "Ridgeline")?;
        }
        Ok(None)
    })?;
    open_channel(phone)?;
    let words = field(phone, MESSAGE)?;
    ensure!(words == "Only Mira has this", "the field holds “{words}”");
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
