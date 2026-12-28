//! A phone without Google's services. An app stands in for ntfy or another one that wakes the app
//! with UnifiedPush, and `push.mjs` for the server that such an app has. The rest is real: the app
//! gives the address to its own server, and that one sends a push there when somebody writes.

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
const MESSAGE: &str = "org.unifiedpush.android.connector.MESSAGE";

/// Waits until the app has sent this. `id` is empty if there is none.
fn hears(phone: &Phone, action: &str, id: &str) -> Outcome<Heard> {
    let heard = phone.until(&format!("{action} from the app"), 40, || {
        let all = HEARD.lock().unwrap();
        let mut all = all.iter().rev();
        Ok(all
            .find(|own| own.action == action && own.id == id)
            .cloned())
    })?;
    ensure!(heard.from == APP, "Android says that {heard:?} is from it");
    Ok(heard)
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
    // Whoever comes back may have allowed or installed something meanwhile.
    phone.shell("input keyevent KEYCODE_HOME")?;
    open(phone)?;
    let token = hears(phone, REGISTER, "")?.token;
    ensure!(token.len() >= 32, "others could guess the token");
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
        Ok((status == "200").then_some(push))
    })?;
    ensure!(push.contains("messageId"), "the push names nothing: {push}");
    ensure!(!push.contains(&words), "the push has the message in it");
    if !leaves_out("pass on") {
        // Whatever comes without the token wakes nobody.
        let guess = [("token", "a guess"), ("id", "guess")];
        phone.send(MESSAGE, &guess, Some(push.as_bytes()))?;
        let second = [("token", &*token), ("id", "second")];
        phone.send(MESSAGE, &second, Some(push.as_bytes()))?;
        hears(phone, RECEIVED, "second")?;
        let is_answered = HEARD.lock().unwrap().iter().any(|own| own.id == "guess");
        ensure!(!is_answered, "the app listens to anybody");
    }
    phone.until("the notice with the message", 30, || {
        let notices = phone.shell("dumpsys notification --noredact")?;
        Ok(notices.contains(&words).then_some(()))
    })
}
