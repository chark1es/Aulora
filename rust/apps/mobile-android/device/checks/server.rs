//! The app itself with the real server, which `device/server/start.sh` starts and fills.
//! `device/server/people.mjs` has the same names.

use super::{accessibility::BUTTON, ensure};
use crate::phone::{APP, MAIN, Outcome, Phone};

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

/// Everything that Theo sees, in the order of the list.
fn lists(phone: &Phone) -> Outcome {
    phone.find("Trips")?;
    phone.find("north-ridge, Huts and maps")?;
    // A name comes in a request of its own.
    phone.find("Mira Solen")?;
    let rows = phone.settled()?;
    let place = |label: &str| rows.iter().position(|row| row.label() == label);
    ensure!(
        place("Trips") < place("north-ridge, Huts and maps")
            && place("north-ridge, Huts and maps") < place("Mira Solen"),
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
    phone.find("north-ridge, Huts and maps")?;
    phone.find("Ridgeline")?;
    Ok(())
}
