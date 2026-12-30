//! The desktop portal tells before someone logs out and waits for an answer for about a
//! second. While something would be lost, Aulora then holds the logout back. The desktop
//! shows that and lets its person log out anyway. Without such a portal nothing asks.
use super::Event;
use async_channel::Sender;
use std::{
    collections::HashMap,
    sync::{Mutex, PoisonError, mpsc},
    thread,
    time::Duration,
};
use zbus::{
    blocking::{Connection, Proxy},
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const INHIBIT: &str = "org.freedesktop.portal.Inhibit";
/// Names our own monitor among those of other apps.
const TOKEN: &str = "aulora";

/// States of the session, and what can be held back, as the portal counts them.
const RUNNING: u32 = 1;
const QUERY_END: u32 = 2;
const LOGOUT: u32 = 1;

/// The portal goes on without an answer after a second.
const ANSWER: Duration = Duration::from_millis(700);

/// Who waits for [`answer`].
static ASKED: Mutex<Option<mpsc::Sender<bool>>> = Mutex::new(None);
/// What holds the logout back now.
static HELD: Mutex<Option<(Connection, OwnedObjectPath)>> = Mutex::new(None);

pub fn install(events: Sender<Event>) {
    // Tests have no desktop, and must not talk to the one that they run on.
    if cfg!(test) {
        return;
    }
    // Without the thread or the portal the desktop doesn't ask, as before.
    let _ = thread::Builder::new()
        .name("session".into())
        .spawn(move || watch(&events));
}

/// Whether the session may end, from the interface's thread.
pub fn answer(may_end: bool) {
    let asked = ASKED.lock().unwrap_or_else(PoisonError::into_inner).take();
    if let Some(asked) = asked {
        let _ = asked.send(may_end);
    }
}

/// Somebody is asked first, so the portal needn't wait any longer to hold the logout back.
pub fn asks() {
    answer(false);
}

/// The app ends now, or its person wants it to stay.
pub fn release(ends: bool) {
    // The portal can still wait for the first answer.
    answer(ends);
    settle();
}

/// Nothing holds the logout back any more. The portal can be slow, so don't wait for it.
fn settle() {
    let held = HELD.lock().unwrap_or_else(PoisonError::into_inner).take();
    let Some((connection, request)) = held else {
        return;
    };
    let _ = thread::Builder::new().spawn(move || {
        let interface = Some("org.freedesktop.portal.Request");
        connection.call_method(Some(PORTAL), request.as_str(), interface, "Close", &())
    });
}

fn ask(events: &Sender<Event>) -> bool {
    let (sender, answered) = mpsc::channel();
    ASKED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .replace(sender);
    // An app that is too busy to answer could well lose something.
    events.try_send(Event::SessionEnds).is_ok() && answered.recv_timeout(ANSWER) == Ok(true)
}

/// Where the portal puts what this connection makes.
fn own_path(kind: &str, sender: &str) -> String {
    let sender = sender.trim_start_matches(':').replace('.', "_");
    format!("{PATH}/{kind}/{sender}/{TOKEN}")
}

fn watch(events: &Sender<Event>) -> zbus::Result<()> {
    let connection = Connection::session()?;
    let inhibit = Proxy::new(&connection, PORTAL, PATH, INHIBIT)?;
    let changes = inhibit.receive_signal("StateChanged")?;
    let options = HashMap::from([
        ("handle_token", Value::from(TOKEN)),
        ("session_handle_token", Value::from(TOKEN)),
    ]);
    let _: OwnedObjectPath = inhibit.call("CreateMonitor", &("", options))?;
    let sender = connection.unique_name().map(ToString::to_string);
    let own = own_path("session", &sender.unwrap_or_default());
    for change in changes {
        let body = change.body();
        let (session, state): (ObjectPath<'_>, HashMap<String, OwnedValue>) = body.deserialize()?;
        if session.as_str() != own {
            continue;
        }
        let state = state.get("session-state");
        match state.and_then(|state| u32::try_from(state).ok()) {
            Some(QUERY_END) => {
                if !ask(events) {
                    hold(&connection, &inhibit)?;
                }
                let _: () = inhibit.call("QueryEndResponse", &(&session,))?;
            }
            // Its person decided against it, so the next logout asks again.
            Some(RUNNING) => settle(),
            _ => {}
        }
    }
    Ok(())
}

fn hold(connection: &Connection, inhibit: &Proxy<'_>) -> zbus::Result<()> {
    settle();
    let reason = "Something in Aulora isn’t saved or sent.";
    let options = HashMap::from([("reason", Value::from(reason))]);
    let request: OwnedObjectPath = inhibit.call("Inhibit", &("", LOGOUT, options))?;
    HELD.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .replace((connection.clone(), request));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_monitor_is_known_by_its_connection() {
        assert_eq!(
            own_path("session", ":1.42"),
            "/org/freedesktop/portal/desktop/session/1_42/aulora"
        );
    }

    /// One after the other, since there is only one session.
    #[test]
    fn an_app_that_does_not_answer_in_time_holds_the_logout() {
        let (events, received) = async_channel::unbounded();
        for (says, may_end) in [(Some(true), true), (Some(false), false), (None, false)] {
            let received = received.clone();
            let app = thread::spawn(move || {
                assert_eq!(received.recv_blocking(), Ok(Event::SessionEnds));
                if let Some(says) = says {
                    answer(says);
                }
            });
            assert_eq!(ask(&events), may_end, "{says:?}");
            app.join().unwrap();
        }
    }
}
