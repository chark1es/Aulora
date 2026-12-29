//! Newer versions of the app: `aulora-client-update` decides and does the work, and this shows
//! it. Nothing is replaced before somebody agrees, and never during a call.
use crate::{people::VERSION, spare, trust::SystemTrust};
use aulora_account::now;
use aulora_api_client::Origin;
use aulora_client_update::{
    Done, Event, FEED, KEY, NoWay, Order, PAGE, Phase, Setup, Updates, Version, Way, Web, Worker,
    links,
};
use aulora_ui_gpui::{
    diagnostics::{Level, record},
    features::{Feature, Host, Manifest, Screen, open_external},
    kit::{self, Kind},
};
use aulora_workspace::Route;
use gpui::{
    AnyElement, AnyView, App, AppContext, Context, Entity, EventEmitter, FocusHandle, SharedString,
    Subscription, Window, prelude::*,
};
use rustls::ClientConfig;
use std::{
    collections::BTreeSet,
    hash::{BuildHasher, Hasher, RandomState},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

/// Between two looks at the clock.
const EVERY: Duration = Duration::from_secs(60);

/// What the app has to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Wish {
    /// Somebody agreed. See that nothing is lost, and then call [`Updating::install`].
    /// It is about this version, and no newer one.
    Restart(String),
    /// The new version is in its place.
    Finish(Done),
    /// It couldn't be installed, so this one goes on.
    Stay,
}

pub struct Updating {
    updates: Updates,
    /// Nothing if this copy doesn't update itself.
    worker: Option<Worker>,
    no_way: Option<NoWay>,
    /// Servers that were asked already whether they take this version.
    online: BTreeSet<String>,
    in_call: bool,
}

impl EventEmitter<Wish> for Updating {}

/// Any number. It only spreads the questions of many apps over an hour.
fn chance() -> u64 {
    RandomState::new().build_hasher().finish()
}

fn web() -> Option<Web> {
    let builder = ClientConfig::builder();
    let trust = Arc::new(SystemTrust::new(builder.crypto_provider()));
    let tls = builder
        .dangerous()
        // The judgement of the system, as for servers.
        .with_custom_certificate_verifier(trust)
        .with_no_client_auth();
    Web::new(tls, &format!("Aulora/{VERSION}"))
}

/// The way in which this app came here, if it is a package of ours.
fn way() -> Result<Way, NoWay> {
    if cfg!(test) || option_env!("AULORA_VERSION").is_none() {
        return Err(NoWay::Unknown);
    }
    Way::here()
}

impl Updating {
    fn idle(no_way: Option<NoWay>) -> Self {
        Self {
            updates: Updates::default(),
            worker: None,
            no_way,
            online: BTreeSet::new(),
            in_call: false,
        }
    }

    /// `folder` is where this app keeps its files.
    pub fn start(folder: Option<PathBuf>, cx: &mut App) -> Entity<Self> {
        let way = way();
        if let Ok(Way::AppImage(image)) = &way {
            let image = image.clone();
            // It asks other programs, which can take a moment.
            std::thread::spawn(move || {
                if let Err(error) = links::register(&image) {
                    record(Level::Warning, "links", format!("register: {error}"));
                }
            });
        }
        let updating = cx.new(|_| Self::idle(way.as_ref().err().copied()));
        let (Ok(way), Some(folder), Ok(version)) = (way, folder, Version::parse(VERSION)) else {
            return updating;
        };
        let (sender, happened) = async_channel::unbounded();
        let setup = Setup {
            version,
            way,
            feed: FEED.into(),
            key: KEY.into(),
            room: folder.join("update"),
        };
        // Fails only once the app is ending.
        let worker = Worker::start(setup, web, move |it| drop(sender.try_send(it)));
        match worker {
            Ok(worker) => updating.update(cx, |this, _| this.worker = Some(worker)),
            Err(error) => record(Level::Error, "updates", format!("start: {error}")),
        }
        let this = updating.downgrade();
        cx.spawn(async move |cx| {
            loop {
                let ticked = this.update(cx, |this, cx| {
                    let order = this.updates.tick(now().unix, chance());
                    this.give(order, cx);
                });
                if ticked.is_err() {
                    return;
                }
                cx.background_executor().timer(EVERY).await;
            }
        })
        .detach();
        let this = updating.downgrade();
        cx.spawn(async move |cx| {
            while let Ok(event) = happened.recv().await {
                let asks = cx.background_executor().spawn(async { spare::is_spare() });
                let spare = asks.await;
                let heard = this.update(cx, |this, cx| this.hear(event, spare, cx));
                if heard.is_err() {
                    return;
                }
            }
        })
        .detach();
        updating
    }

    fn give(&mut self, order: Option<Order>, cx: &mut Context<Self>) {
        if let Some(order) = order {
            if let Some(worker) = &self.worker {
                worker.give(order);
            }
            cx.notify();
        }
    }

    pub(crate) fn hear(&mut self, event: Event, spare: bool, cx: &mut Context<Self>) {
        let failed = matches!(event, Event::Installed(Err(_)));
        let order = self.updates.handle(event, now().unix, spare);
        self.give(order, cx);
        if failed {
            cx.emit(Wish::Stay);
        }
        if let Some(problem) = self.updates.problem() {
            record(Level::Warning, "updates", problem.to_string());
        }
        if let Some(done) = self.updates.take_done() {
            cx.emit(Wish::Finish(done));
        }
        cx.notify();
    }

    /// The servers that are connected now. Each is asked once whether it takes this version,
    /// and again after it was away: it may have been updated.
    pub fn follow(&mut self, online: Vec<Origin>, cx: &mut Context<Self>) {
        let names: BTreeSet<_> = online.iter().map(|it| it.as_str().to_owned()).collect();
        let new = online.into_iter();
        let new: Vec<_> = new
            .filter(|it| !self.online.contains(it.as_str()))
            .collect();
        self.online = names;
        if !new.is_empty() {
            self.give(Some(Order::Look(new)), cx);
        }
    }

    pub fn set_call(&mut self, in_call: bool, cx: &mut Context<Self>) {
        if self.in_call != in_call {
            self.in_call = in_call;
            cx.notify();
        }
    }

    #[cfg(test)]
    pub fn phase(&self) -> Phase {
        self.updates.phase()
    }

    /// See [`Updates::take_news`].
    pub fn take_news(&mut self) -> Option<(Phase, String)> {
        self.updates.take_news()
    }

    fn ask(&mut self, cx: &mut Context<Self>) {
        let order = self.updates.ask(now().unix, chance());
        self.give(order, cx);
    }

    pub fn load(&mut self, cx: &mut Context<Self>) {
        let order = self.updates.load();
        self.give(order, cx);
    }

    /// The version that can be loaded or installed now.
    pub fn offered(&self) -> Option<String> {
        let offer = self.updates.offer()?;
        Some(offer.version.to_string())
    }

    /// Only after somebody agreed to this version, and once nothing can be lost. False if there is
    /// another one meanwhile.
    pub fn install(&mut self, version: &str, cx: &mut Context<Self>) -> bool {
        let order = self.updates.install(version);
        let begins = order.is_some();
        self.give(order, cx);
        begins
    }
}

pub struct UpdatesFeature(pub Entity<Updating>);

impl Feature for UpdatesFeature {
    fn manifest(&self) -> Manifest {
        Manifest {
            id: "updates",
            name: "Updates",
            glyph: "download",
        }
    }
    fn title(&self, route: &Route) -> Option<SharedString> {
        route.is_home().then(|| "Updates".into())
    }
    fn open(&self, _: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen> {
        let updating = self.0.clone();
        Rc::new(UpdatesScreen(cx.new(|cx| UpdatesView {
            _follows: cx.observe(&updating, |_, _, cx| cx.notify()),
            updating,
            host,
            focus: cx.focus_handle().tab_stop(true),
        })))
    }
}

struct UpdatesScreen(Entity<UpdatesView>);
impl Screen for UpdatesScreen {
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).focus.clone()
    }
    fn revision(&self, _: &App) -> u64 {
        0
    }
}

struct UpdatesView {
    updating: Entity<Updating>,
    host: Host,
    focus: FocusHandle,
    _follows: Subscription,
}

/// What a button does.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Press {
    Ask,
    Load,
    /// For the version that the screen names.
    Restart(String),
    Page,
}

/// What the screen says about where the update is, and the button for that.
#[derive(Debug, PartialEq, Eq)]
struct Said {
    status: String,
    more: Option<String>,
    button: Option<(&'static str, Press, bool)>,
}

fn said(updating: &Updating) -> Said {
    let updates = &updating.updates;
    let say = |status: String| Said {
        status,
        more: None,
        button: None,
    };
    if let Some(no_way) = updating.no_way {
        return Said {
            button: Some(("Open the page with the apps", Press::Page, true)),
            ..say(no_way.message().into())
        };
    }
    let next = updates.offer().map(|it| it.version.to_string());
    let next = next.unwrap_or_default();
    let ask = Some(("Check for updates", Press::Ask, true));
    match updates.phase() {
        Phase::Idle => {
            let status = match (updates.asked_at(), updates.wanted().next()) {
                (None, _) => "Not checked yet.",
                (_, Some(_)) => "There is no newer version yet. Aulora goes on looking for it.",
                _ => "You have the newest version.",
            };
            Said {
                button: ask,
                ..say(status.into())
            }
        }
        Phase::Asking => say("Looking for a newer version…".into()),
        Phase::Found => Said {
            button: Some(("Download", Press::Load, true)),
            ..say(format!("Aulora {next} is there."))
        },
        Phase::Loading(far) => Said {
            // Not in the status, because screen readers would say each number.
            more: far.map(|far| format!("{far} %")),
            ..say(format!("Downloading Aulora {next}…"))
        },
        Phase::Ready => {
            let more = if updating.in_call {
                "You’re in a call. Restart once it is over."
            } else {
                "Aulora closes for a moment and opens again. Your messages and drafts stay."
            };
            Said {
                more: Some(more.into()),
                button: Some((
                    "Restart now",
                    Press::Restart(next.clone()),
                    !updating.in_call,
                )),
                ..say(format!("Aulora {next} is ready."))
            }
        }
        Phase::Installing => say(format!("Installing Aulora {next}…")),
        Phase::Installed => say(format!("Aulora {next} is installed and starts now.")),
    }
}

impl UpdatesView {
    fn press(&mut self, press: Press, cx: &mut Context<Self>) {
        self.updating.update(cx, |updating, cx| match press {
            Press::Ask => updating.ask(cx),
            Press::Load => updating.load(cx),
            Press::Restart(version) => cx.emit(Wish::Restart(version)),
            Press::Page => {
                open_external(PAGE, cx);
            }
        });
    }
}

impl Render for UpdatesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = self.host.colors(cx);
        let id = |name: &str| self.host.control_id(name);
        let updating = self.updating.read(cx);
        let updates = &updating.updates;
        let Said {
            status,
            more,
            button,
        } = said(updating);
        let wanted: Vec<AnyElement> = updates
            .wanted()
            .map(|(server, minimum)| {
                let host = server.split_once("://").map_or(server, |(_, host)| host);
                let words = format!("{host} needs Aulora {minimum} or newer.");
                kit::text(words).into_any_element()
            })
            .collect();
        let problem = updates.problem().map(ToString::to_string);
        let notes = updates.offer().map(|it| it.notes.trim().to_owned());
        let notes = notes.filter(|notes| !notes.is_empty());
        let button = button.map(|(words, press, enabled)| {
            kit::button(colors, id("updates.go"), words, Kind::Main, enabled).when(enabled, |x| {
                x.on_click(cx.listener(move |this, _, _, cx| this.press(press.clone(), cx)))
            })
        });
        kit::page(id("updates"), "Updates")
            .track_focus(&self.focus)
            .child(
                kit::column()
                    .child(kit::title(id("updates.title"), "Updates"))
                    .child(kit::muted(colors, format!("This is Aulora {VERSION}.")))
                    .children(wanted)
                    .child(kit::status(colors, id("updates.status"), status, false))
                    .children(more.map(kit::text))
                    .children(
                        problem.map(|it| kit::status(colors, id("updates.problem"), it, true)),
                    )
                    .children(button)
                    .when_some(notes, |x, notes| {
                        x.child(kit::section(id("updates.notes"), "What is new"))
                            .children(notes.lines().map(|line| kit::text(line.to_owned())))
                    }),
            )
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::desktop::Desktop;
    use aulora_client_update::{Offer, Package, Problem};
    use gpui::TestAppContext;

    /// One that hears what a test says.
    pub fn played(cx: &mut App) -> Entity<Updating> {
        cx.new(|_| Updating::idle(None))
    }

    pub fn found(version: &str) -> Event {
        Event::Answered(Ok(Some(Offer {
            version: Version::parse(version).unwrap(),
            notes: "Better calls.".into(),
            package: Package {
                url: "https://a.test/a".into(),
                signature: String::new(),
            },
        })))
    }

    pub fn make_ready(updating: &Entity<Updating>, cx: &mut App) {
        updating.update(cx, |updating, cx| {
            updating.hear(found("2.0.1"), true, cx);
            updating.hear(Event::Loaded(Ok(())), true, cx);
        });
    }

    /// A newer version is loaded, and somebody has heard of it.
    pub fn offered(desktop: &Rc<Desktop>, cx: &mut App) -> Entity<Updating> {
        let updating = played(cx);
        desktop.keep_updated(updating.clone(), cx);
        make_ready(&updating, cx);
        updating.update(cx, |updating, _| updating.take_news());
        updating
    }

    /// The one for Windows, which waits for the app to end.
    pub fn installer_waits(updating: &Entity<Updating>, cx: &mut App) {
        let done = Event::Installed(Ok(Done::Quit));
        updating.update(cx, |updating, cx| updating.hear(done, true, cx));
    }

    /// The new version is in its place now.
    pub fn exchange(updating: &Entity<Updating>, cx: &mut App) {
        let done = Event::Installed(Ok(Done::Restart(None)));
        updating.update(cx, |updating, cx| updating.hear(done, true, cx));
    }

    #[test]
    fn a_copy_that_somebody_built_leads_to_the_page() {
        let said = said(&Updating::idle(Some(NoWay::Unknown)));
        assert_eq!(said.button.unwrap().1, Press::Page);
    }

    #[gpui::test]
    fn each_step_has_its_words_and_its_button(cx: &mut TestAppContext) {
        let updating = cx.update(played);
        let look = |cx: &mut TestAppContext| updating.read_with(cx, |it, _| said(it));
        let hear = |event, spare, cx: &mut TestAppContext| {
            updating.update(cx, |it, cx| it.hear(event, spare, cx));
        };
        assert_eq!(look(cx).status, "Not checked yet.");
        hear(Event::Answered(Ok(None)), true, cx);
        assert_eq!(
            look(cx).button,
            Some(("Check for updates", Press::Ask, true))
        );
        hear(found("2.0.1"), false, cx);
        assert_eq!(look(cx).button, Some(("Download", Press::Load, true)));
        updating.update(cx, Updating::load);
        hear(Event::Moved(Some(40)), false, cx);
        assert_eq!(look(cx).more.as_deref(), Some("40 %"));
        hear(Event::Loaded(Ok(())), false, cx);
        let restart = |enabled| Some(("Restart now", Press::Restart("2.0.1".into()), enabled));
        assert_eq!(look(cx).button, restart(true));
        // A call goes on in any case.
        updating.update(cx, |it, cx| it.set_call(true, cx));
        assert_eq!(look(cx).button, restart(false));
        updating.update(cx, |it, cx| it.set_call(false, cx));
        assert!(!updating.update(cx, |it, cx| it.install("2.0.0", cx)));
        assert!(updating.update(cx, |it, cx| it.install("2.0.1", cx)));
        assert_eq!(look(cx).button, None);
        hear(Event::Installed(Err(Problem::Declined)), false, cx);
        assert_eq!(look(cx).button, restart(true));
    }
}
