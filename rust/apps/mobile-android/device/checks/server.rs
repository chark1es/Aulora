//! The app itself with the real server, which `device/server/start.sh` starts and fills.
//! `device/server/people.mjs` has the same names.

use super::{
    accessibility::{BUTTON, audit},
    ensure,
};
use crate::phone::{APP, MAIN, Node, Outcome, Phone};

const SERVER: &str = "localhost:38443";
const PASSWORD: &str = "a-long-Fixture-passphrase-1";
/// Someone in the workspace, and someone who isn't yet.
const THEO: &str = "theo@example.test";
const NORA: &str = "nora@example.test";

// What the fields are called.
const ADDRESS: &str = "Server address";
const EMAIL: &str = "Email";
const SECRET: &str = "Password";
const INVITE: &str = "Invite link or code";
const MESSAGE: &str = "Message";
const SEARCH: &str = "Search messages";
const CHANNEL: &str = "north-ridge";

fn open(phone: &Phone) -> Outcome {
    phone.shell(&format!(
        "am start -W -a android.intent.action.MAIN -c android.intent.category.LAUNCHER -n {MAIN}"
    ))?;
    Ok(())
}

fn field(phone: &Phone, hint: &str) -> Outcome<String> {
    let found = phone.until(&format!("field “{hint}”"), 20, || {
        Ok(phone.app()?.into_iter().find(|node| node.hint == hint))
    })?;
    Ok(found.text)
}

/// As after a new install.
fn begin(phone: &Phone) -> Outcome {
    phone.use_scripted_keyboard()?;
    phone.shell(&format!("pm clear {APP}"))?;
    open(phone)?;
    field(phone, ADDRESS).map(drop)
}

/// A title can have the same words as the button.
fn press_button(phone: &Phone, label: &str) -> Outcome {
    phone.press_system(&format!("button “{label}”"), |node| {
        node.package == APP && node.class == BUTTON && node.enabled && node.label() == label
    })
}

fn choose(phone: &Phone, address: &str) -> Outcome {
    phone.set_text(ADDRESS, address)?;
    press_button(phone, "Continue")
}

fn sign_in(phone: &Phone, email: &str, password: &str) -> Outcome {
    field(phone, EMAIL)?;
    phone.set_text(EMAIL, email)?;
    phone.set_text(SECRET, password)?;
    press_button(phone, "Sign in")
}

fn authority(phone: &Phone, what: &str) -> Outcome {
    let answer = phone.shell(&format!("su 0 sh /data/local/tmp/authority.sh {what}"))?;
    ensure!(answer.trim() == "done", "authority.sh {what}: {answer}");
    Ok(())
}

/// The row of the channel, whatever waits in it.
fn channel(phone: &Phone) -> Outcome<Node> {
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

    // The next process shows it all from its own store, and the draft too.
    phone.set_text(MESSAGE, "And the maps")?;
    phone.settled()?;
    std::thread::sleep(std::time::Duration::from_secs(2));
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
            label.contains(FIRST) && label.contains("rocket 1 with yours")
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

/// Everything that Theo sees, in the order of the list.
fn lists(phone: &Phone) -> Outcome {
    phone.find("Trips")?;
    channel(phone)?;
    // A name comes in a request of its own.
    phone.find("Mira Solen")?;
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

/// The person sees that nothing is current, and that it goes on by itself.
pub fn reconnects(phone: &Phone) -> Outcome {
    let network = |on: bool| -> Outcome {
        let word = if on { "enable" } else { "disable" };
        phone.shell(&format!("svc wifi {word}"))?;
        phone.shell(&format!("svc data {word}"))?;
        Ok(())
    };
    signed_in(phone)?;
    network(false)?;
    let offline = phone.find_start("Offline. ").map(drop);
    // Also after a failure, because the next checks need it.
    network(true)?;
    offline?;
    phone.until("end of the word Offline", 60, || {
        let nodes = phone.app()?;
        let still = nodes.iter().any(|node| {
            let label = node.label();
            label.starts_with("Offline") || label.starts_with("Connecting")
        });
        Ok((!still).then_some(()))
    })?;
    lists(phone)
}

fn signed_in(phone: &Phone) -> Outcome {
    authority(phone, "install")?;
    begin(phone)?;
    choose(phone, SERVER)?;
    sign_in(phone, THEO, PASSWORD)?;
    lists(phone)
}

/// Nothing of the account is left, also in the next process.
pub fn signs_out(phone: &Phone) -> Outcome {
    signed_in(phone)?;
    press_button(phone, "Account")?;
    phone.until("this phone in the list of devices", 20, || {
        let nodes = phone.app()?;
        let found = nodes.iter().any(|n| n.label().ends_with(", This phone"));
        Ok(found.then_some(()))
    })?;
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
