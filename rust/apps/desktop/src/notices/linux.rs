//! Notices on the session bus, as `org.freedesktop.Notifications` shows them, and the number
//! that some docks put on the app's icon.

use crate::{APP_ID, Event};
use async_channel::Sender;
use aulora_client_notices::{Kind, Notice};
use aulora_ui_gpui::diagnostics::{Level, record};
use std::{
    cell::Cell,
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc},
    thread,
    time::Duration,
};
use zbus::{
    blocking::{Connection, MessageIterator, connection::Builder},
    zvariant::Value,
};

const SERVICE: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";

enum Order {
    Show {
        id: String,
        title: String,
        body: String,
        urgent: bool,
    },
    Hide(String),
    Count(u32),
    /// Says that everything before it is done.
    Rest(Sender<()>),
}

/// The bus's numbers for what is on screen, by the ID of each notice.
#[derive(Clone, Default)]
struct Shown(Arc<Mutex<BTreeMap<String, u32>>>);

impl Shown {
    fn all(&self) -> MutexGuard<'_, BTreeMap<String, u32>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn id_of(&self, number: u32) -> Option<String> {
        let all = self.all();
        let found = all.iter().find(|(_, own)| **own == number);
        found.map(|(id, _)| id.clone())
    }
}

/// Hands everything to a thread of its own, because the bus can be slow.
pub struct Shade {
    orders: mpsc::Sender<Order>,
    /// The app ends, see [`Shade::rest`].
    rests: Cell<bool>,
}

impl Shade {
    pub fn start(events: Sender<Event>) -> Option<Self> {
        Self::start_on(Builder::session, events)
    }

    fn start_on(
        bus: impl FnOnce() -> zbus::Result<Builder<'static>> + Send + 'static,
        events: Sender<Event>,
    ) -> Option<Self> {
        let (orders, received) = mpsc::channel();
        let run = move || {
            if let Err(error) = run(bus, &received, &events) {
                // An error of the bus has no words of a notice in it.
                record(Level::Warning, "notices", format!("bus: {error}"));
            }
        };
        let thread = thread::Builder::new().name("notices".into()).spawn(run);
        thread.is_ok().then_some(Self {
            orders,
            rests: Cell::new(false),
        })
    }

    pub fn show(&self, notice: &Notice, body: String) {
        self.order(Order::Show {
            id: notice.id.clone(),
            title: notice.title.clone(),
            body,
            urgent: notice.kind == Kind::Ring,
        });
    }

    pub fn hide(&self, id: &str) {
        self.order(Order::Hide(id.to_owned()));
    }

    pub fn count(&self, count: u32) {
        self.order(Order::Count(count));
    }

    /// The app ends, and shows nothing from here on: that would stay on the screen without it. `ends`
    /// gets a word once everything is done that was asked for until now. False without a bus: then
    /// nothing is on the screen either.
    pub fn rest(&self, ends: Sender<()>) -> bool {
        self.rests.set(true);
        self.orders.send(Order::Rest(ends)).is_ok()
    }

    fn order(&self, order: Order) {
        if self.rests.get() && matches!(order, Order::Show { .. }) {
            return;
        }
        // Without a bus there is nobody to show it.
        let _ = self.orders.send(order);
    }
}

/// Some of these services read the body as markup. What someone writes must never become a
/// link or a picture there.
fn guarded(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn run(
    bus: impl FnOnce() -> zbus::Result<Builder<'static>>,
    orders: &mpsc::Receiver<Order>,
    events: &Sender<Event>,
) -> zbus::Result<()> {
    let connection = bus()?.method_timeout(Duration::from_secs(5)).build()?;
    let shown = Shown::default();
    // Listen before the first one is shown.
    let rule = format!("type='signal',interface='{SERVICE}',path='{PATH}'");
    let signals = MessageIterator::for_match_rule(rule.as_str(), &connection, Some(64))?;
    let (heard, clicks) = (shown.clone(), events.clone());
    thread::Builder::new()
        .name("notice-clicks".into())
        .spawn(move || {
            for message in signals.flatten() {
                let header = message.header();
                let member = header.member().map(|member| member.as_str().to_owned());
                let body = message.body();
                match member.as_deref() {
                    Some("ActionInvoked") => {
                        let clicked = body.deserialize::<(u32, String)>().ok();
                        if let Some(id) = clicked.and_then(|(number, _)| heard.id_of(number)) {
                            // Fails only once the app is ending.
                            let _ = clicks.try_send(Event::Notice(id));
                        }
                    }
                    Some("NotificationClosed") => {
                        if let Ok((number, _)) = body.deserialize::<(u32, u32)>() {
                            heard.all().retain(|_, own| *own != number);
                        }
                    }
                    _ => {}
                }
            }
        })?;
    // Asked with the first notice, since a service can start only then.
    let mut markup = None;
    for order in orders {
        // One that fails doesn't end the others: the service can come back.
        let done = match order {
            Order::Show {
                id,
                title,
                body,
                urgent,
            } => {
                let markup = *markup.get_or_insert_with(|| has_markup(&connection));
                let body = if markup { guarded(&body) } else { body };
                show(&connection, &shown, &id, &title, &body, urgent)
            }
            Order::Hide(id) => {
                let number = shown.all().remove(&id);
                number.map_or(Ok(()), |number| {
                    let close = connection.call_method(
                        Some(SERVICE),
                        PATH,
                        Some(SERVICE),
                        "CloseNotification",
                        &number,
                    );
                    close.map(drop)
                })
            }
            Order::Rest(ends) => {
                // Nobody may wait for it any more.
                let _ = ends.try_send(());
                Ok(())
            }
            Order::Count(count) => connection.emit_signal(
                None::<&str>,
                "/com/canonical/unity/launcherentry/1",
                "com.canonical.Unity.LauncherEntry",
                "Update",
                &(
                    format!("application://{APP_ID}.desktop"),
                    HashMap::from([
                        ("count", Value::from(i64::from(count))),
                        ("count-visible", Value::from(count > 0)),
                    ]),
                ),
            ),
        };
        if let Err(error) = done {
            record(Level::Warning, "notices", format!("bus: {error}"));
        }
    }
    Ok(())
}

/// Guards the text if nobody answers.
fn has_markup(connection: &Connection) -> bool {
    let reply = connection.call_method(Some(SERVICE), PATH, Some(SERVICE), "GetCapabilities", &());
    let all = reply.and_then(|reply| reply.body().deserialize::<Vec<String>>());
    all.map_or(true, |all| all.iter().any(|one| one == "body-markup"))
}

fn show(
    connection: &Connection,
    shown: &Shown,
    id: &str,
    title: &str,
    body: &str,
    urgent: bool,
) -> zbus::Result<()> {
    let older = shown.all().get(id).copied().unwrap_or(0);
    let hints: HashMap<&str, Value<'_>> = HashMap::from([
        ("desktop-entry", Value::from(APP_ID)),
        ("category", Value::from("im.received")),
        // The app plays its own.
        ("suppress-sound", Value::from(true)),
        ("urgency", Value::from(if urgent { 2_u8 } else { 1_u8 })),
    ]);
    // This action is a click on the notice itself.
    let actions = ["default", "Open"];
    let reply = connection.call_method(
        Some(SERVICE),
        PATH,
        Some(SERVICE),
        "Notify",
        &(
            "Aulora",
            older,
            APP_ID,
            title,
            body,
            actions.as_slice(),
            hints,
            -1_i32,
        ),
    )?;
    let number: u32 = reply.body().deserialize()?;
    shown.all().insert(id.to_owned(), number);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tray::Bus;
    use std::time::Instant;
    use zbus::{interface, zvariant::OwnedValue};

    /// What the service got: the number to replace, the title and the body.
    type Got = Arc<Mutex<Vec<(u32, String, String)>>>;

    struct Service {
        got: Got,
        closed: Arc<Mutex<Vec<u32>>>,
        /// How long it takes to take one away.
        slow: Duration,
    }

    #[interface(name = "org.freedesktop.Notifications")]
    impl Service {
        fn get_capabilities(&self) -> Vec<String> {
            vec!["body".into(), "body-markup".into(), "actions".into()]
        }

        #[allow(clippy::too_many_arguments)]
        fn notify(
            &self,
            _app: &str,
            replaces: u32,
            _icon: &str,
            title: String,
            body: String,
            _actions: Vec<String>,
            _hints: HashMap<String, OwnedValue>,
            _expires: i32,
        ) -> u32 {
            let mut got = self.got.lock().unwrap();
            got.push((replaces, title, body));
            if replaces > 0 {
                replaces
            } else {
                got.len() as u32
            }
        }

        fn close_notification(&self, number: u32) {
            thread::sleep(self.slow);
            self.closed.lock().unwrap().push(number);
        }
    }

    fn until(what: &str, done: impl Fn() -> bool) {
        let limit = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < limit, "{what}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn order(id: &str, body: &str) -> Order {
        Order::Show {
            id: id.into(),
            title: "Kai".into(),
            body: body.into(),
            urgent: false,
        }
    }

    #[test]
    fn a_notice_is_shown_replaced_clicked_and_taken_away() {
        let bus = Bus::new();
        let (got, closed) = (Got::default(), Arc::new(Mutex::new(vec![])));
        let service = bus
            .builder()
            .serve_at(
                PATH,
                Service {
                    got: got.clone(),
                    closed: closed.clone(),
                    slow: Duration::ZERO,
                },
            )
            .unwrap()
            .name(SERVICE)
            .unwrap()
            .build()
            .unwrap();
        let (events, received) = async_channel::unbounded();
        let builder = bus.builder();
        let shade = Shade::start_on(move || Ok(builder), events).unwrap();
        shade.order(order("a", "<img src=x> & more"));
        shade.order(order("b", "hello"));
        shade.order(order("a", "again"));
        until("three notices", || got.lock().unwrap().len() == 3);
        let all = got.lock().unwrap().clone();
        assert_eq!(all[0].2, "&lt;img src=x&gt; &amp; more");
        assert_eq!([all[0].0, all[1].0, all[2].0], [0, 0, 1]);

        // The second one is clicked. A number of another app says nothing.
        for number in [77_u32, 2] {
            service
                .emit_signal(
                    None::<&str>,
                    PATH,
                    SERVICE,
                    "ActionInvoked",
                    &(number, "default"),
                )
                .unwrap();
        }
        until("a click", || !received.is_empty());
        assert_eq!(received.try_recv(), Ok(Event::Notice("b".into())));

        shade.hide("a");
        // Nobody knows this one, so nothing is closed for it.
        shade.hide("c");
        until("it is gone", || !closed.lock().unwrap().is_empty());
        shade.hide("b");
        until("both are gone", || closed.lock().unwrap().len() == 2);
        assert_eq!(*closed.lock().unwrap(), [1, 2]);
    }

    /// The app ends right after it has asked for that.
    #[test]
    fn whoever_waits_goes_on_once_a_slow_service_has_taken_all_away() {
        let bus = Bus::new();
        let (got, closed) = (Got::default(), Arc::new(Mutex::new(vec![])));
        let service = Service {
            got: got.clone(),
            closed: closed.clone(),
            slow: Duration::from_millis(200),
        };
        let _service = bus
            .builder()
            .serve_at(PATH, service)
            .unwrap()
            .name(SERVICE)
            .unwrap()
            .build()
            .unwrap();
        let (events, _clicks) = async_channel::unbounded();
        let builder = bus.builder();
        let shade = Shade::start_on(move || Ok(builder), events).unwrap();
        for id in ["a", "b", "c"] {
            shade.order(order(id, "hello"));
        }
        for id in ["a", "b", "c"] {
            shade.hide(id);
        }
        let (ends, ended) = async_channel::bounded(1);
        assert!(shade.rest(ends));
        // A server tells something while the app waits for that.
        shade.order(order("d", "too late"));
        ended.recv_blocking().unwrap();
        assert_eq!(closed.lock().unwrap().len(), 3);
        // Once this is done, so is whatever was asked for before it.
        let (ends, ended) = async_channel::bounded(1);
        assert!(shade.rest(ends));
        ended.recv_blocking().unwrap();
        let got = got.lock().unwrap();
        assert!(got.iter().all(|(.., body)| body == "hello"), "{got:?}");
    }
}
