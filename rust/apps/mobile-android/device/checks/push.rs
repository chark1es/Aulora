//! A phone without Google's services. An app stands in for ntfy or another one that wakes the app
//! with UnifiedPush, and `push.mjs` for the server that such an app has. The rest is real: the app
//! gives the address to its own server, and that one sends a push there when somebody writes.
//!
//! Both stand-ins are as strict as the protocol allows: the app has to say which server may send,
//! and a push has to be sealed and signed.

use super::{
    boards::once,
    ensure, leaves_out,
    server::{asks, does, http, open, signed_in},
};
use crate::{
    android::since,
    callbacks::distributor::{HEARD, Heard},
    phone::{APP, Outcome, Phone},
};

/// Where `push.mjs` listens.
const PORT: u16 = 38446;

const REGISTER: &str = "org.unifiedpush.android.distributor.REGISTER";
const RECEIVED: &str = "org.unifiedpush.android.distributor.MESSAGE_ACK";
const ADDRESS: &str = "org.unifiedpush.android.connector.NEW_ENDPOINT";
const FAILED: &str = "org.unifiedpush.android.connector.REGISTRATION_FAILED";
const MESSAGE: &str = "org.unifiedpush.android.connector.MESSAGE";

/// Waits until the app has sent this. `id` is empty if there is none.
fn hears(phone: &Phone, action: &str, id: &str) -> Outcome<Heard> {
    hears_that(phone, action, |own| own.id == id)
}

fn hears_that(phone: &Phone, action: &str, is_it: impl Fn(&Heard) -> bool) -> Outcome<Heard> {
    let heard = phone.until(&format!("{action} from the app"), 40, || {
        let all = HEARD.lock().unwrap();
        let mut all = all.iter().rev();
        Ok(all.find(|own| own.action == action && is_it(own)).cloned())
    })?;
    ensure!(heard.from == APP, "Android says that {heard:?} is from it");
    Ok(heard)
}

/// What `push.mjs` has. It says it in hexadecimal digits, because a sealed push is no text.
fn unhex(text: &str) -> Option<Vec<u8>> {
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    if pairs.is_empty() || !rest.is_empty() {
        return None;
    }
    let digit = |byte: u8| char::from(byte).to_digit(16);
    let byte = |[high, low]: &[u8; 2]| u8::try_from(digit(*high)? * 16 + digit(*low)?).ok();
    pairs.iter().map(byte).collect()
}

/// Mira writes while the app is closed, and Theo reads it in a notice.
pub fn wakes(phone: &Phone) -> Outcome {
    HEARD.lock().unwrap().clear();
    phone.stands_in(true)?;
    let outcome = is_woken(phone);
    phone.stands_in(false)?;
    outcome
}

fn is_woken(phone: &Phone) -> Outcome {
    signed_in(phone)?;
    if since(33) {
        phone.shell(&format!(
            "pm grant {APP} android.permission.POST_NOTIFICATIONS"
        ))?;
    }
    // Whoever comes back may have allowed or installed something meanwhile. The app looks for that
    // once it is in front again, so it has to have been away.
    phone.shell("input keyevent KEYCODE_HOME")?;
    phone.until("the app behind the home screen", 20, || {
        let all = phone.shell("dumpsys activity activities")?;
        let own = format!("{APP} ");
        let mut parts = all.split("packageName=");
        let is_away = |part: &str| part.starts_with(&own) && part.contains("state=STOPPED");
        Ok(parts.any(is_away).then_some(()))
    })?;
    open(phone)?;
    let first = hears(phone, REGISTER, "")?;
    ensure!(
        first.vapid.is_empty(),
        "nobody has asked for a key: {first:?}"
    );
    let refused = [("token", &*first.token), ("reason", "VAPID_REQUIRED")];
    phone.send(FAILED, &refused, None)?;
    let second = hears_that(phone, REGISTER, |own| !own.vapid.is_empty())?;
    let (token, vapid) = (second.token, second.vapid);
    ensure!(token.len() >= 32, "others could guess the token");
    ensure!(
        token != first.token,
        "it asks with the token that was refused"
    );
    let path = once("up").replace(' ', "-");
    let address = format!("http://127.0.0.1:{PORT}/{path}");
    let first = [("token", &*token), ("endpoint", &*address), ("id", "first")];
    phone.send(ADDRESS, &first, None)?;
    hears(phone, RECEIVED, "first")?;
    phone.until("the server that knows the address", 30, || {
        let devices = asks("theo", "notifications.devices", "{}")?;
        Ok(devices.contains(r#""push":true"#).then_some(()))
    })?;

    // Android may end an app that nobody looks at, and does so here.
    phone.shell("input keyevent KEYCODE_HOME")?;
    phone.until("the end of the process", 20, || {
        phone.shell(&format!("am kill {APP}"))?;
        Ok(phone.pid(APP)?.is_none().then_some(()))
    })?;
    let words = once("The bridge is closed");
    let channel = does("mira", "access.open_direct", r#"{"users": ["@theo"]}"#)?;
    let args = format!(r#"{{"channel": {channel}, "body": "{words}"}}"#);
    does("mira", "chat.send", &args)?;
    let push = phone.until("a push from the server", 60, || {
        let (status, push) = http(PORT, &format!("GET /{path}"), "")?;
        ensure!(status != "400", "push.mjs refused it: {push}");
        Ok((status == "200").then_some(push))
    })?;
    // The key that proves who sends it, and then the push itself.
    let (key, push) = push
        .trim()
        .split_once(' ')
        .ok_or("push.mjs says something else")?;
    ensure!(
        key == vapid,
        "another server than the app has named sends: {key}"
    );
    let push = unhex(push).ok_or("the push arrived damaged")?;
    let has = |what: &str| push.windows(what.len()).any(|part| part == what.as_bytes());
    ensure!(push.len() > 100, "the push is empty");
    ensure!(
        !has("messageId") && !has(&words),
        "others can read the push"
    );
    if !leaves_out("pass on") {
        // Whatever comes without the token wakes nobody.
        let guess = [("token", "a guess"), ("id", "guess")];
        phone.send(MESSAGE, &guess, Some(&push))?;
        let second = [("token", &*token), ("id", "second")];
        phone.send(MESSAGE, &second, Some(&push))?;
        hears(phone, RECEIVED, "second")?;
        let is_answered = HEARD.lock().unwrap().iter().any(|own| own.id == "guess");
        ensure!(!is_answered, "the app listens to anybody");
    }
    phone.until("the notice with the message", 30, || {
        let notices = phone.shell("dumpsys notification --noredact")?;
        Ok(notices.contains(&words).then_some(()))
    })
}
