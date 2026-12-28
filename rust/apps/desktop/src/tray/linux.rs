//! A StatusNotifierItem with a `com.canonical.dbusmenu` menu on the session
//! bus. There is a tray while `org.kde.StatusNotifierWatcher` has an owner,
//! says a host is registered and has accepted the item. Stock GNOME has none.
use super::*;
use async_channel::Sender;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError, mpsc},
    thread,
};
use zbus::{
    blocking::{Connection, MessageIterator, connection::Builder},
    interface,
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Structure, Value},
};

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const MENU: &str = "com.canonical.dbusmenu";

/// The state that D-Bus threads and the app share.
struct Shared {
    call: CallState,
    badge: Badge,
    /// Raised with every change, so a host knows which menu it has.
    revision: u32,
    /// `None` until the bus is reached.
    connection: Option<Connection>,
    /// The watcher that accepted the item.
    accepted_by: Option<String>,
    present: bool,
}

#[derive(Clone)]
pub struct Tray(Arc<Mutex<Shared>>);

impl Tray {
    pub fn start(call: CallState, events: Sender<Event>) -> Result<Self, String> {
        Self::start_on(Builder::session, call, events)
    }

    /// Returns at once. Slow or missing buses are a background matter.
    fn start_on(
        bus: impl FnOnce() -> zbus::Result<Builder<'static>> + Send + 'static,
        call: CallState,
        events: Sender<Event>,
    ) -> Result<Self, String> {
        let tray = Self(Arc::new(Mutex::new(Shared {
            call,
            badge: Badge::default(),
            revision: 1,
            connection: None,
            accepted_by: None,
            present: false,
        })));
        let running = tray.clone();
        thread::Builder::new()
            .name("tray".into())
            .spawn(move || {
                let why = match running.run(bus, &events) {
                    Ok(()) => "The session bus has ended".into(),
                    Err(error) => error.to_string(),
                };
                aulora_ui_gpui::diagnostics::record(
                    aulora_ui_gpui::diagnostics::Level::Warning,
                    "tray",
                    why,
                );
                // Nobody looks any more, so there is none to rely on.
                running.report(false, &events);
            })
            .map_err(|error| error.to_string())?;
        Ok(tray)
    }

    fn shared(&self) -> MutexGuard<'_, Shared> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn update(&self, call: CallState, badge: Badge) {
        let (connection, revision, looks) = {
            let mut shared = self.shared();
            let looks = words(shared.call, shared.badge) != words(call, badge);
            shared.call = call;
            shared.badge = badge;
            shared.revision += 1;
            (shared.connection.clone(), shared.revision, looks)
        };
        // Without a bus there is no menu on screen to bring up to date.
        if let Some(connection) = connection {
            let _ = connection.emit_signal(
                None::<&str>,
                MENU_PATH,
                MENU,
                "LayoutUpdated",
                &(revision, 0_i32),
            );
            if looks {
                const ITEM: &str = "org.kde.StatusNotifierItem";
                for signal in ["NewIcon", "NewToolTip", "NewTitle"] {
                    let _ = connection.emit_signal(None::<&str>, ITEM_PATH, ITEM, signal, &());
                }
            }
        }
    }

    fn run(
        &self,
        bus: impl FnOnce() -> zbus::Result<Builder<'static>>,
        events: &Sender<Event>,
    ) -> zbus::Result<()> {
        let connection = bus()?
            .serve_at(ITEM_PATH, Notifier(self.clone(), events.clone()))?
            .serve_at(
                MENU_PATH,
                Menu {
                    tray: self.clone(),
                    events: events.clone(),
                },
            )?
            .build()?;
        self.shared().connection = Some(connection.clone());
        // Listen before looking, so that nothing falls in between.
        let owners = MessageIterator::for_match_rule(
            format!(
                "type='signal',sender='org.freedesktop.DBus',\
                 member='NameOwnerChanged',arg0='{WATCHER}'"
            )
            .as_str(),
            &connection,
            Some(16),
        )?;
        let hosts = MessageIterator::for_match_rule(
            format!("type='signal',interface='{WATCHER}'").as_str(),
            &connection,
            Some(64),
        )?;
        // Only this thread looks. Two at once could report in the wrong order
        // and leave the app closing to a tray that has gone.
        let (changed, changes) = mpsc::channel();
        let other = changed.clone();
        thread::Builder::new()
            .name("tray-hosts".into())
            .spawn(move || {
                for message in hosts.flatten() {
                    let header = message.header();
                    let member = header.member().map(|member| member.as_str());
                    if member.is_some_and(|it| it.starts_with("StatusNotifierHost"))
                        && other.send(()).is_err()
                    {
                        break;
                    }
                }
            })?;
        thread::Builder::new()
            .name("tray-owner".into())
            .spawn(move || {
                for _ in owners.flatten() {
                    if changed.send(()).is_err() {
                        break;
                    }
                }
            })?;
        self.look(&connection, events);
        while changes.recv().is_ok() {
            // One look answers for all that has happened until now.
            while changes.try_recv().is_ok() {}
            self.look(&connection, events);
        }
        Ok(())
    }

    /// Finds out whether there is a tray now and puts the icon in it.
    fn look(&self, connection: &Connection, events: &Sender<Event>) {
        let present = self.join(connection).unwrap_or(false);
        self.report(present, events);
    }

    fn report(&self, present: bool, events: &Sender<Event>) {
        let mut shared = self.shared();
        if std::mem::replace(&mut shared.present, present) != present {
            let _ = events.try_send(Event::TrayPresent(present));
        }
    }

    fn join(&self, connection: &Connection) -> zbus::Result<bool> {
        let owner: String = connection
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "GetNameOwner",
                &WATCHER,
            )
            .and_then(|reply| reply.body().deserialize())
            .inspect_err(|_| self.shared().accepted_by = None)?;
        // Ask the watcher itself. A cached answer could be from an old one.
        let host: OwnedValue = connection
            .call_method(
                Some(owner.as_str()),
                WATCHER_PATH,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(WATCHER, "IsStatusNotifierHostRegistered"),
            )?
            .body()
            .deserialize()?;
        if self.shared().accepted_by.as_ref() != Some(&owner) {
            let name = connection
                .unique_name()
                .map(|name| name.as_str().to_owned())
                .unwrap_or_default();
            connection.call_method(
                Some(owner.as_str()),
                WATCHER_PATH,
                Some(WATCHER),
                "RegisterStatusNotifierItem",
                &name,
            )?;
            self.shared().accepted_by = Some(owner);
        }
        Ok(bool::try_from(host).unwrap_or(false))
    }
}

type Pixmap = Vec<(i32, i32, Vec<u8>)>;

struct Notifier(Tray, Sender<Event>);

impl Notifier {
    fn words(&self) -> String {
        let shared = self.0.shared();
        words(shared.call, shared.badge)
    }
}

#[interface(name = "org.kde.StatusNotifierItem")]
impl Notifier {
    #[zbus(property)]
    fn category(&self) -> &str {
        "Communications"
    }
    #[zbus(property)]
    fn id(&self) -> &str {
        "aulora"
    }
    #[zbus(property)]
    fn title(&self) -> String {
        self.words()
    }
    #[zbus(property)]
    fn status(&self) -> &str {
        "Active"
    }
    #[zbus(property)]
    fn window_id(&self) -> i32 {
        0
    }
    #[zbus(property)]
    fn icon_name(&self) -> &str {
        ""
    }
    #[zbus(property)]
    fn icon_pixmap(&self) -> Pixmap {
        let badge = self.0.shared().badge;
        [22, 32, 64]
            .map(|size| {
                // ARGB in network order.
                let argb = marked(size, badge)
                    .chunks(4)
                    .flat_map(|pixel| [pixel[3], pixel[0], pixel[1], pixel[2]])
                    .collect();
                (size as i32, size as i32, argb)
            })
            .into()
    }
    #[zbus(property)]
    fn overlay_icon_name(&self) -> &str {
        ""
    }
    #[zbus(property)]
    fn attention_icon_name(&self) -> &str {
        ""
    }
    #[zbus(property)]
    fn tool_tip(&self) -> (String, Pixmap, String, String) {
        (String::new(), vec![], self.words(), String::new())
    }
    #[zbus(property)]
    fn item_is_menu(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn menu(&self) -> OwnedObjectPath {
        ObjectPath::from_static_str_unchecked(MENU_PATH).into()
    }

    fn activate(&self, _x: i32, _y: i32) {
        send(&self.1, Choice::Show);
    }
    fn secondary_activate(&self, _x: i32, _y: i32) {
        send(&self.1, Choice::Show);
    }
    /// Hosts draw the menu from [`Menu`] themselves.
    fn context_menu(&self, _x: i32, _y: i32) {}
    fn scroll(&self, _delta: i32, _orientation: &str) {}
}

type Properties = HashMap<String, OwnedValue>;
/// An item, its properties and its children, which are items in variants.
type Node = (i32, Properties, Vec<OwnedValue>);

struct Menu {
    tray: Tray,
    events: Sender<Event>,
}

/// IDs name the choice and not the position, so a click on a menu that has
/// changed since does what its label said.
fn id_of(choice: Choice) -> i32 {
    match choice {
        Choice::Mute => 1,
        Choice::Deafen => 2,
        Choice::LeaveCall => 3,
        Choice::Show => 4,
        Choice::Quit => 5,
    }
}

fn properties(item: Item) -> Properties {
    let mut all: Properties = HashMap::new();
    all.insert(
        "label".into(),
        OwnedValue::from(zbus::zvariant::Str::from(item.label)),
    );
    all.insert("enabled".into(), true.into());
    all.insert("visible".into(), true.into());
    if let Some(on) = item.checked {
        let kind = zbus::zvariant::Str::from_static("checkmark");
        all.insert("toggle-type".into(), OwnedValue::from(kind));
        all.insert("toggle-state".into(), i32::from(on).into());
    }
    all
}

impl Menu {
    fn items(&self) -> Vec<Item> {
        items(self.tray.shared().call)
    }
    fn root(&self) -> Properties {
        let kind = zbus::zvariant::Str::from_static("submenu");
        HashMap::from([("children-display".into(), OwnedValue::from(kind))])
    }
    fn click(&self, id: i32, event: &str) {
        if event == "clicked"
            && let Some(item) = self.items().into_iter().find(|it| id_of(it.choice) == id)
        {
            send(&self.events, item.choice);
        }
    }
}

#[interface(name = "com.canonical.dbusmenu")]
impl Menu {
    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }
    #[zbus(property)]
    fn text_direction(&self) -> &str {
        "ltr"
    }
    #[zbus(property)]
    fn status(&self) -> &str {
        "normal"
    }
    #[zbus(property)]
    fn icon_theme_path(&self) -> Vec<String> {
        vec![]
    }

    fn get_layout(
        &self,
        parent: i32,
        depth: i32,
        _names: Vec<String>,
    ) -> zbus::fdo::Result<(u32, Node)> {
        let revision = self.tray.shared().revision;
        let items = self.items();
        if parent != 0 {
            let item = items.into_iter().find(|it| id_of(it.choice) == parent);
            let item = item.ok_or_else(|| zbus::fdo::Error::InvalidArgs("no such item".into()))?;
            return Ok((revision, (parent, properties(item), vec![])));
        }
        let children = if depth == 0 { vec![] } else { items };
        let children = children
            .into_iter()
            .map(|item| {
                let node: Node = (id_of(item.choice), properties(item), vec![]);
                OwnedValue::try_from(Value::from(Structure::from(node)))
            })
            .collect::<Result<_, _>>()
            .map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?;
        Ok((revision, (0, self.root(), children)))
    }

    fn get_group_properties(&self, ids: Vec<i32>, _names: Vec<String>) -> Vec<(i32, Properties)> {
        let mut all = vec![(0, self.root())];
        all.extend(
            self.items()
                .into_iter()
                .map(|item| (id_of(item.choice), properties(item))),
        );
        // No IDs asks for every item.
        all.retain(|(id, _)| ids.is_empty() || ids.contains(id));
        all
    }

    fn get_property(&self, id: i32, name: &str) -> zbus::fdo::Result<OwnedValue> {
        self.get_group_properties(vec![id], vec![])
            .pop()
            .and_then(|(_, mut all)| all.remove(name))
            .ok_or_else(|| zbus::fdo::Error::InvalidArgs("no such property".into()))
    }

    fn event(&self, id: i32, event: &str, _data: Value<'_>, _time: u32) {
        self.click(id, event);
    }

    fn event_group(&self, events: Vec<(i32, String, OwnedValue, u32)>) -> Vec<i32> {
        for (id, event, _, _) in events {
            self.click(id, &event);
        }
        vec![]
    }

    fn about_to_show(&self, _id: i32) -> bool {
        false
    }

    fn about_to_show_group(&self, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        (vec![], vec![])
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader},
        process::{Child, Command, Stdio},
        time::{Duration, Instant},
    };

    /// A session bus of its own, so a test never meets a real tray.
    pub struct Bus(Child, String);
    impl Bus {
        pub fn new() -> Self {
            let mut daemon = Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--nopidfile", "--print-address=1"])
                .stdout(Stdio::piped())
                .spawn()
                .expect("dbus-daemon, from the README's list of packages");
            let mut address = String::new();
            BufReader::new(daemon.stdout.take().unwrap())
                .read_line(&mut address)
                .unwrap();
            Self(daemon, address.trim().to_owned())
        }
        pub fn builder(&self) -> Builder<'static> {
            Builder::address(self.1.as_str()).unwrap()
        }
    }
    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    struct Watcher {
        host: bool,
        items: Arc<Mutex<Vec<String>>>,
    }
    #[interface(name = "org.kde.StatusNotifierWatcher")]
    impl Watcher {
        #[zbus(property)]
        fn is_status_notifier_host_registered(&self) -> bool {
            self.host
        }
        fn register_status_notifier_item(&self, service: &str) {
            self.items.lock().unwrap().push(service.to_owned());
        }
    }

    fn next(events: &async_channel::Receiver<Event>) -> Event {
        let limit = Instant::now() + Duration::from_secs(10);
        loop {
            match events.try_recv() {
                Ok(event) => return event,
                Err(_) => assert!(Instant::now() < limit, "no event"),
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn the_icon_follows_the_tray_host_as_it_comes_and_goes() {
        let bus = Bus::new();
        let (events, received) = async_channel::unbounded();
        let builder = bus.builder();
        let call = CallState {
            active: true,
            ..Default::default()
        };
        let tray = Tray::start_on(move || Ok(builder), call, events).unwrap();
        thread::sleep(Duration::from_millis(300));
        assert!(received.try_recv().is_err(), "no watcher is no tray");

        // A watcher without a host accepts items that nobody sees.
        let items = Arc::new(Mutex::new(vec![]));
        let watcher = bus
            .builder()
            .serve_at(
                WATCHER_PATH,
                Watcher {
                    host: false,
                    items: items.clone(),
                },
            )
            .unwrap()
            .name(WATCHER)
            .unwrap()
            .build()
            .unwrap();
        let limit = Instant::now() + Duration::from_secs(10);
        while items.lock().unwrap().is_empty() {
            assert!(Instant::now() < limit, "not registered");
            thread::sleep(Duration::from_millis(10));
        }
        assert!(received.try_recv().is_err());
        let server = watcher.object_server();
        let served = server.interface::<_, Watcher>(WATCHER_PATH).unwrap();
        served.get_mut().host = true;
        watcher
            .emit_signal(
                None::<&str>,
                WATCHER_PATH,
                WATCHER,
                "StatusNotifierHostRegistered",
                &(),
            )
            .unwrap();
        assert_eq!(next(&received), Event::TrayPresent(true));
        let item = items.lock().unwrap()[0].clone();
        assert_eq!(items.lock().unwrap().len(), 1, "registered once");

        // The host reads the menu and clicks in it.
        let labels = || {
            let reply = watcher
                .call_method(
                    Some(item.as_str()),
                    MENU_PATH,
                    Some(MENU),
                    "GetGroupProperties",
                    &(Vec::<i32>::new(), Vec::<String>::new()),
                )
                .unwrap();
            let body = reply.body();
            let all: Vec<(i32, Properties)> = body.deserialize().unwrap();
            all.into_iter()
                .filter_map(|(_, mut it)| String::try_from(it.remove("label")?).ok())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            labels(),
            ["Mute", "Deafen", "Leave call", "Show Aulora", "Quit Aulora"]
        );
        let layout = watcher
            .call_method(
                Some(item.as_str()),
                MENU_PATH,
                Some(MENU),
                "GetLayout",
                &(0_i32, -1_i32, Vec::<String>::new()),
            )
            .unwrap();
        let body = layout.body();
        let (_, (root, _, children)): (u32, Node) = body.deserialize().unwrap();
        assert_eq!((root, children.len()), (0, 5));
        watcher
            .call_method(
                Some(item.as_str()),
                MENU_PATH,
                Some(MENU),
                "Event",
                &(
                    id_of(Choice::LeaveCall),
                    "clicked",
                    Value::from(0_i32),
                    0_u32,
                ),
            )
            .unwrap();
        assert_eq!(next(&received), Event::Tray(Choice::LeaveCall));
        let badge = Badge {
            count: 2,
            dot: true,
        };
        tray.update(CallState::default(), badge);
        let title = watcher
            .call_method(
                Some(item.as_str()),
                ITEM_PATH,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.kde.StatusNotifierItem", "Title"),
            )
            .unwrap();
        let title: OwnedValue = title.body().deserialize().unwrap();
        assert_eq!(String::try_from(title).unwrap(), "Aulora, 2 for you");
        assert_eq!(labels(), ["Show Aulora", "Quit Aulora"]);

        // Without its watcher the tray is gone, so the app must know.
        watcher.release_name(WATCHER).unwrap();
        assert_eq!(next(&received), Event::TrayPresent(false));

        // So is one whose bus has ended.
        watcher.request_name(WATCHER).unwrap();
        assert_eq!(next(&received), Event::TrayPresent(true));
        drop(bus);
        assert_eq!(next(&received), Event::TrayPresent(false));
    }
}
