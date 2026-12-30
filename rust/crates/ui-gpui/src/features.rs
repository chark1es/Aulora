//! How a feature plugs into the shell. A feature is one module that says what
//! it is called, which of its objects can be opened and how to draw one. The
//! shell gives it tabs, splits, windows, links, Jump and restart for free.
//! See "Adding a feature" in this crate's README.
use super::*;
use aulora_workspace::{Link, Restore, Route, valid_id};
use std::{cell::RefCell, rc::Rc};

/// What the shell shows for a feature before it draws anything itself.
#[derive(Clone, Copy, Debug)]
pub struct Manifest {
    /// The first part of its routes. Taking the ID of a sample feature, such
    /// as `board`, replaces the sample wherever the shell offers it.
    pub id: &'static str,
    /// The name in the rail and in Jump.
    pub name: &'static str,
    /// An icon from `assets`.
    pub glyph: &'static str,
}

/// One feature, registered once for every window.
pub trait Feature: 'static {
    fn manifest(&self) -> Manifest;

    /// The tab's title before its screen sets one. `None` refuses the route:
    /// the feature has no such kind of object. Don't say here whether an
    /// object exists or may be seen. The screen shows that once it knows.
    fn title(&self, route: &Route) -> Option<SharedString>;

    /// What a restart does with a tab on this route. Nothing seals the file that remembers
    /// the tabs, and `Reopen` writes the route there as it is. So say that only of an ID that
    /// tells nothing by itself, such as one that the server made. A name, such as that of a
    /// repository, does. Unless a feature says so, only its home comes back.
    fn restore(&self, route: &Route) -> Restore {
        if route.is_home() {
            Restore::Reopen
        } else {
            Restore::Home
        }
    }

    /// More destinations for Jump on the server with this ID. The feature's home is always
    /// there.
    fn destinations(&self, _server: &str, _cx: &App) -> Vec<(SharedString, Route)> {
        Vec::new()
    }

    /// Someone types this in Jump. Whoever has to ask for more destinations does it now, has
    /// them in [`Self::destinations`] afterwards, and refreshes the windows. Those that don't
    /// have the phrase in their name aren't shown.
    fn look_up(&self, _server: &str, _phrase: &str, _cx: &mut App) {}

    /// The page with what [`Self::search`] finds. Its title says what is searched. `None` if
    /// there is nothing to look through.
    fn results(&self) -> Option<Route> {
        None
    }

    /// Someone looks for a phrase with the window's own field. [`Self::results`] opens next.
    fn search(&self, _server: &str, _phrase: &str, _cx: &mut App) {}

    /// What is still on its way to this server, and is lost if the app ends now or someone
    /// signs out: one whole sentence for the question that comes before that, such as "A card
    /// is still being moved." Leave out what goes on after a restart, and what belongs to one
    /// screen: see [`Screen::unsaved`].
    fn busy(&self, _server: &str, _cx: &App) -> Option<SharedString> {
        None
    }

    /// Opens a view of its own for one tab. Two tabs on one route call this
    /// twice and should share a model. The shell is being changed meanwhile, and
    /// [`Host`] says what that means.
    fn open(&self, route: &Route, host: Host, cx: &mut App) -> Rc<dyn Screen>;
}

/// One tab's view of a route. Dropped when the tab closes.
pub trait Screen: 'static {
    fn view(&self) -> AnyView;

    /// Where the keyboard goes when the tab is chosen.
    fn focus_handle(&self, cx: &App) -> FocusHandle;

    /// A place to come back to, such as the ID of the top row. It is written
    /// to disk, so it must be an ID and never content.
    fn anchor(&self, _cx: &App) -> Option<String> {
        None
    }
    /// What of its object someone sees right now beside the object itself, such as the ID of an
    /// open thread. `None` while something else is in its place, like a picture over a
    /// conversation. It decides what [`Shell::in_front`] says, and so what needs no notice.
    fn within(&self, _cx: &App) -> Option<Vec<String>> {
        Some(vec![])
    }
    /// Shows a place from [`Self::anchor`] or a link. It may no longer exist.
    fn show(&self, _anchor: &str, _cx: &mut App) {}

    /// All the work in this screen that is nowhere else, for the screen that
    /// takes its place when the tab moves to another window or its window
    /// comes back from the tray. It stays in memory. The new screen has to
    /// return exactly what [`Self::restore_draft`] gave it, right away, or the
    /// tab stays where it is.
    fn draft(&self, _cx: &App) -> Option<SharedString> {
        None
    }
    fn restore_draft(&self, _draft: &SharedString, _cx: &mut App) {}

    /// The same work in words, for someone to copy if the new screen refuses the
    /// draft. After that it is gone.
    fn draft_in_words(&self, cx: &App) -> Option<SharedString> {
        self.draft(cx)
    }

    /// Changes with every change to the unsaved work. People agree to lose
    /// something, and it can change while the question is still open. Return 0
    /// if there is never any work, or if [`Self::draft`] has all of it.
    fn revision(&self, cx: &App) -> u64;

    /// Whether the screen holds work that would be lost with it. The shell
    /// asks before it closes or replaces such a screen, and the app before it
    /// ends. Say false for a draft that the feature keeps elsewhere. A screen
    /// that says true without a [`Self::draft`] can't move to another window.
    fn unsaved(&self, cx: &App) -> bool {
        self.draft(cx).is_some_and(|draft| !draft.trim().is_empty())
    }

    /// Work in here that other tabs show as well, so that [`Self::unsaved`] is false: what they
    /// share, and how many of them there are. To close one loses nothing. Whatever takes all of
    /// them away has to ask, see [`Shell::shared_work`].
    fn shared(&self, _cx: &App) -> Option<(EntityId, usize)> {
        None
    }

    /// What was open beside the object itself, and which part had the keyboard, in a word of the
    /// screen's own. `focus` is what had it when the window closed to the tray. Nothing if a new
    /// screen is the same by itself.
    fn part(&self, _focus: Option<&FocusHandle>, _cx: &App) -> Option<String> {
        None
    }
    /// Goes on from [`Self::part`] of the screen that this one takes the place of. It can be
    /// called before there is anything in it.
    fn come_back(&self, _part: &str, _cx: &mut App) {}

    /// Opens the screen's own Find. False leaves Mod+F without an effect.
    fn find(&self, _w: &mut Window, _cx: &mut App) -> bool {
        false
    }
}

/// Something that is in front of whoever looks at a window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    /// The ID of the server.
    pub server: SharedString,
    pub route: Route,
    /// From [`Screen::within`].
    pub within: Vec<String>,
}

impl Shell {
    /// What someone sees in this window now, one for each pane that is drawn. Empty unless they
    /// work in it.
    /// Ask when something arrives: the shell doesn't hear of changes inside a screen.
    pub fn in_front(&self, w: &Window, cx: &App) -> Vec<Seen> {
        if !w.is_window_active() || self.has_cover() || self.detached {
            return vec![];
        }
        if self.stands_in(cx).is_some() {
            return vec![];
        }
        let Some(server) = self.profile.read(cx).at(self.server) else {
            return vec![];
        };
        let width = self.width(w);
        // A window that is too narrow for all panes draws only this one.
        let only = self.columns(width).collapsed(width);
        let only = only.then(|| self.workspace.focused());
        let mut leaves = self.workspace.root().leaves();
        leaves.retain(|leaf| only.is_none_or(|only| leaf.id == only));
        let seen = leaves.iter().filter_map(|leaf| {
            let tab = leaf.active();
            let within = match self.views.screens.get(&tab) {
                Some(screen) => screen.within(cx)?,
                None => vec![],
            };
            Some(Seen {
                server: server.id.clone(),
                route: route_of(*self.views.routes.get(&tab)?)?,
                within,
            })
        });
        seen.collect()
    }
}

/// Where [`Host::open`] puts a destination.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Place {
    /// The tab that already shows it, or else a new one beside this one.
    #[default]
    Here,
    NewTab,
    /// The other pane, splitting the window if there is only one.
    OtherPane,
}

/// What a feature can still ask while the shell calls it. The shell is being changed then, and
/// reading it would panic.
struct Lent {
    shell: EntityId,
    /// Which feature is called, and with what. For whoever asks for something else.
    feature: SharedString,
    call: &'static str,
    /// The server of each slot.
    servers: Vec<Option<SharedString>>,
    colors: &'static t::Palette,
}

thread_local! {
    /// One call can lead to another one, also of another window.
    static LENT: RefCell<Vec<Lent>> = const { RefCell::new(vec![]) };
}

/// The call lasts as long as this.
pub(super) struct Lending(());

impl Drop for Lending {
    fn drop(&mut self) {
        LENT.with_borrow_mut(|all| all.pop());
    }
}

impl Shell {
    /// Hold the result while calling a feature or a screen from an update of the shell.
    #[must_use]
    pub(super) fn lend(&self, route: Tab, call: &'static str, cx: &Context<Self>) -> Lending {
        let feature =
            route_of(route).map_or("a sample".into(), |it| it.feature().to_owned().into());
        let profile = self.profile.read(cx);
        let lent = Lent {
            shell: cx.entity_id(),
            feature,
            call,
            servers: profile.ids(),
            colors: self.colors(),
        };
        LENT.with_borrow_mut(|all| all.push(lent));
        Lending(())
    }
}

/// A screen's way back to the shell and the tab it is in.
///
/// The shell is being changed while it calls [`Feature::open`], [`Screen::show`],
/// [`Screen::find`] and [`Screen::restore_draft`]. Everything here works then too, except for
/// [`Self::is_shown`]: a debug build panics and names the feature, and any other says false.
#[derive(Clone)]
pub struct Host {
    shell: WeakEntity<Shell>,
    server: usize,
    tab: Tab,
    /// Tells this screen from any other that its tab has had, also on the same
    /// route. An answer can come after the tab has moved on, or gone away and
    /// back, and then it is no business of this one.
    mount: u64,
}

impl Host {
    /// The ID of the server this tab belongs to. It never changes.
    pub fn server(&self, cx: &App) -> Option<SharedString> {
        if let Some(server) = self.lent(|lent| lent.servers.get(self.server).cloned()) {
            return server.flatten();
        }
        self.read(cx, "the server", |shell| {
            Some(shell.profile.read(cx).at(self.server)?.id.clone())
        })?
    }

    /// The palette of the tab's window.
    pub fn colors(&self, cx: &App) -> &'static t::Palette {
        if let Some(colors) = self.lent(|lent| lent.colors) {
            return colors;
        }
        self.shell
            .read_with(cx, |shell, _| shell.colors())
            .unwrap_or(Scheme::Dark.palette())
    }

    /// The accessibility ID of a control in this tab. Two tabs can show the
    /// same screen side by side, so a screen's own names aren't enough.
    pub fn control_id(&self, name: &str) -> SharedString {
        format!("{name}.view.{}", self.tab.0).into()
    }

    /// What the shell has lent, if it is calling a feature right now.
    fn lent<R>(&self, f: impl FnOnce(&Lent) -> R) -> Option<R> {
        LENT.with_borrow(|all| {
            let own = self.shell.entity_id();
            all.iter().rfind(|lent| lent.shell == own).map(f)
        })
    }

    /// Reads the shell, for the screens that belong to it. `what` is for whoever does it while
    /// the shell calls them.
    pub(super) fn read<R>(
        &self,
        cx: &App,
        what: &'static str,
        f: impl FnOnce(&Shell) -> R,
    ) -> Option<R> {
        let caller = self.lent(|lent| format!("{} in {}", lent.feature, lent.call));
        if let Some(caller) = caller {
            if cfg!(debug_assertions) {
                panic!(
                    "{caller} asks its host for {what}, and the window is being changed. Ask \
                     while drawing, or in `cx.defer`."
                );
            }
            return None;
        }
        self.shell.read_with(cx, |shell, _| f(shell)).ok()
    }

    /// Changes the shell, or does so right after it has called this feature.
    fn change(
        &self,
        cx: &mut App,
        f: impl FnOnce(&Self, &mut Shell, &mut Context<Shell>) + 'static,
    ) {
        let host = self.clone();
        let change = move |cx: &mut App| {
            let _ = host
                .shell
                .clone()
                .update(cx, |shell, cx| f(&host, shell, cx));
        };
        if self.lent(|_| ()).is_some() {
            cx.defer(change);
        } else {
            change(cx);
        }
    }

    /// Opens a web or mail link in the browser, or says why it doesn't.
    pub fn open_external(&self, url: &str, cx: &mut App) {
        if !open_external(url, cx) {
            self.announce(NOT_OPENED, cx);
        }
    }

    /// Whether someone who looks at the window sees this screen: its tab is in front, on
    /// the server that is shown, with nothing over the window.
    pub fn is_shown(&self, cx: &App) -> bool {
        let shown = self.read(cx, "whether it is shown", |shell| {
            let leaves = shell.workspace.root().leaves();
            shell.server == self.server
                && !shell.has_cover()
                && shell.stands_in(cx).is_none()
                && !shell.detached
                && self.has_tab(shell)
                && leaves.iter().any(|leaf| leaf.active() == self.tab)
        });
        shown.unwrap_or_default()
    }

    /// The same while the window itself is in front of the other apps. What has to be read
    /// before something may happen counts only then: a window behind another one draws, too.
    pub fn is_looked_at(&self, cx: &App) -> bool {
        let looks = self.read(cx, "whether it is looked at", |shell| shell.looked_at);
        looks.unwrap_or_default() && self.is_shown(cx)
    }

    /// Calls `f` whenever the window's tabs change, such as for [`Self::is_shown`] and
    /// [`Self::is_looked_at`]. Also for changes that have nothing to do with this screen.
    pub fn observe<T: 'static>(
        &self,
        cx: &mut Context<T>,
        mut f: impl FnMut(&mut T, &mut Context<T>) + 'static,
    ) -> Option<Subscription> {
        let shell = self.shell.upgrade()?;
        Some(cx.observe(&shell, move |this, _, cx| f(this, cx)))
    }

    /// Whether the tab still shows this screen.
    fn has_tab(&self, shell: &Shell) -> bool {
        shell.views.mounts.get(&self.tab) == Some(&self.mount)
    }

    /// Names the tab, also for readers. Another tab on the same object, here or
    /// on another server, has its own name.
    pub fn set_title(&self, title: impl Into<SharedString>, cx: &mut App) {
        let title = title.into();
        self.change(cx, |host, shell, cx| {
            if host.has_tab(shell) {
                shell.views.titles.insert(host.tab, title);
                cx.notify();
            }
        });
    }

    /// Follows a link inside the app. A route no feature takes does nothing.
    pub fn open(&self, route: &Route, place: Place, w: &mut Window, cx: &mut App) {
        self.go(route, None, place, w, cx);
    }

    /// The same, and then shows a place in it, as a link does. See [`Screen::show`].
    pub fn open_at(&self, route: &Route, at: &str, place: Place, w: &mut Window, cx: &mut App) {
        self.go(route, Some(at.to_owned()), place, w, cx);
    }

    fn go(&self, route: &Route, at: Option<String>, place: Place, w: &mut Window, cx: &mut App) {
        let Some(route) = resolve(route) else { return };
        let (host, w) = (self.clone(), w.window_handle());
        cx.defer(move |cx| {
            let _ = w.update(cx, |_, w, cx| {
                host.shell.update(cx, |shell, cx| {
                    // Someone who has gone on doesn't want to be taken elsewhere.
                    if shell.server == host.server && host.has_tab(shell) {
                        let (new, across) = (place == Place::NewTab, place == Place::OtherPane);
                        shell.visit(route, false, new, across, w, cx);
                        if let Some(at) = at {
                            shell.show_place(shell.workspace.current().active(), &at, cx);
                        }
                    }
                })
            });
        });
    }

    /// Asks the app for what only it can do with accounts, such as signing out of
    /// [`Self::server`].
    pub fn request(&self, request: AccountRequest, cx: &mut App) {
        self.change(cx, move |host, shell, cx| {
            if shell.server == host.server && host.has_tab(shell) {
                cx.emit(request);
            }
        });
    }

    /// Closes this tab without asking about [`Screen::unsaved`] work.
    pub fn close(&self, w: &mut Window, cx: &mut App) {
        let (host, w) = (self.clone(), w.window_handle());
        cx.defer(move |cx| {
            let _ = w.update(cx, |_, w, cx| {
                host.shell.update(cx, |shell, cx| {
                    if host.has_tab(shell) && shell.workspace.root().owner(host.tab).is_some() {
                        shell.command(Command::Discard(host.tab), w, cx);
                    }
                })
            });
        });
    }

    /// Says `message` once through the status region, with a toast. Also after
    /// the screen has gone, for the end of something that it had begun.
    pub fn announce(&self, message: &'static str, cx: &mut App) {
        self.change(cx, move |_, shell, cx| shell.announce(message, cx));
    }

    /// The link that opens this route, for Copy link.
    pub fn link(&self, route: &Route, at: Option<&str>, cx: &App) -> Option<Link> {
        Link::new(&self.server(cx)?, route.clone(), at).ok()
    }
}

/// The sample screens, by the number the shell knows them by. A feature that
/// registers with the same first part takes its place.
const SAMPLES: [(&str, &str); 18] = [
    ("chat/channel/design-review", "design-review"),
    ("board/board/launch", "Launch board"),
    ("chat/direct/theo", "Theo Park"),
    (
        "notes/page/field-trip",
        "Field trip itinerary and packing list",
    ),
    ("drive/file/q3-roadmap", "Q3 roadmap"),
    ("drive/file/field-guide", "Ridgeline field guide.pdf"),
    ("chat/channel/general", "general"),
    ("meetings", "Meetings"),
    ("github", "GitHub"),
    ("calendar", "Calendar"),
    ("chat", "For you"),
    ("chat/channel/announcements", "announcements"),
    ("chat/channel/engineering", "engineering"),
    ("chat/channel/product", "product"),
    ("chat/channel/studio-leads", "studio-leads"),
    ("chat/direct/mira", "Mira Solen"),
    ("chat/direct/nina", "Nina Vale"),
    ("chat/direct/liv", "Liv Chen"),
];
/// Sample features whose home is one of their objects.
const HOMES: [(&str, Tab); 3] = [("board", BOARD), ("notes", NOTES), ("drive", ROADMAP)];

/// Numbers from here on stand for the routes of registered features, so that
/// a route can be copied and compared like the sample ones.
const FIRST: u64 = 1 << 32;

#[derive(Default)]
struct Registry {
    features: Vec<Rc<dyn Feature>>,
    /// The route of `FIRST + i`. Entries are never removed, since a tab, its
    /// history or a closed tab can return to any of them.
    routes: Vec<(Route, SharedString)>,
    numbers: HashMap<Route, Tab>,
}

impl Registry {
    fn feature(&self, id: &str) -> Option<&Rc<dyn Feature>> {
        self.features.iter().find(|it| it.manifest().id == id)
    }
    fn add(&mut self, route: &Route, title: SharedString) -> Tab {
        let tab = Tab(FIRST + self.routes.len() as u64);
        self.routes.push((route.clone(), title));
        self.numbers.insert(route.clone(), tab);
        tab
    }
    fn entry(&self, tab: Tab) -> Option<&(Route, SharedString)> {
        self.routes
            .get(usize::try_from(tab.0.checked_sub(FIRST)?).ok()?)
    }
}

thread_local! {
    // The interface runs on one thread, and titles are needed without `App`.
    static REGISTRY: RefCell<Registry> = RefCell::default();
}

/// Forgets every feature, for a new app on this thread, as in the tests.
pub(super) fn reset() {
    with(|registry| *registry = Registry::default());
}

/// A feature's own code never runs in here, so it is free to call back.
fn with<R>(f: impl FnOnce(&mut Registry) -> R) -> R {
    REGISTRY.with_borrow_mut(f)
}

/// Adds a feature before the first window opens. A second feature with the
/// same ID is a mistake in the program.
pub fn register(feature: impl Feature) {
    with(|registry| {
        let id = feature.manifest().id;
        assert!(Route::home(id).is_ok(), "invalid feature ID");
        assert!(registry.feature(id).is_none(), "feature {id} exists");
        registry.features.push(Rc::new(feature));
    })
}

fn feature_for(route: &Route) -> Option<Rc<dyn Feature>> {
    with(|registry| registry.feature(route.feature()).cloned())
}

/// The shell's number for a route, if a feature or a sample screen takes it.
pub(super) fn resolve(route: &Route) -> Option<Tab> {
    if let Some(tab) = with(|registry| registry.numbers.get(route).copied()) {
        return Some(tab);
    }
    if let Some(feature) = feature_for(route) {
        let title = feature.title(route)?;
        return Some(with(|registry| registry.add(route, title)));
    }
    let text = route.to_string();
    let home = HOMES.iter().find(|(id, _)| *id == text);
    home.map(|(_, tab)| *tab).or_else(|| {
        let index = SAMPLES.iter().position(|(path, _)| *path == text)?;
        Some(Tab(index as u64))
    })
}

/// The typed route behind a number.
pub(super) fn route_of(tab: Tab) -> Option<Route> {
    if let Some((path, _)) = SAMPLES.get(tab.0 as usize) {
        return path.parse().ok();
    }
    typed(tab)
}

/// Where a sample destination leads now: the home of the feature that has
/// replaced it, if any.
pub(super) fn current(tab: Tab) -> Tab {
    let Some((path, _)) = SAMPLES.get(tab.0 as usize) else {
        return tab;
    };
    let home = Route::home(path.split('/').next().unwrap_or_default()).ok();
    home.filter(|home| feature_for(home).is_some())
        .and_then(|home| resolve(&home))
        .unwrap_or(tab)
}

/// What a destination is called before its screen says more.
pub(super) fn title_of(tab: Tab) -> SharedString {
    if let Some((_, title)) = SAMPLES.get(tab.0 as usize) {
        return (*title).into();
    }
    with(|registry| registry.entry(tab).map(|(_, title)| title.clone())).unwrap_or_default()
}

/// The rail tile of a registered feature's route, or its own home when it has
/// no tile. `None` for a sample route.
pub(super) fn family(tab: Tab) -> Option<Tab> {
    let route = typed(tab)?;
    let sample = FEATURES
        .into_iter()
        .find(|tile| SAMPLES[tile.0 as usize].0.split('/').next() == Some(route.feature()));
    sample.or_else(|| resolve(&Route::home(route.feature()).ok()?))
}

pub(super) fn glyph_of(tab: Tab) -> Option<&'static str> {
    with(|registry| {
        let id = registry.entry(tab)?.0.feature().to_owned();
        Some(registry.feature(&id)?.manifest().glyph)
    })
}

/// The route of a registered feature's tab. `None` for a sample.
pub(super) fn typed(tab: Tab) -> Option<Route> {
    with(|registry| registry.entry(tab).map(|(route, _)| route.clone()))
}

/// What a restart does with a tab on this route. The samples reopen.
pub(super) fn restart(tab: Tab) -> Restore {
    typed(tab)
        .and_then(|route| Some(feature_for(&route)?.restore(&route)))
        .unwrap_or_default()
}

/// The pages with what the features find.
pub(super) fn results() -> Vec<Tab> {
    let features = with(|registry| registry.features.clone());
    let pages = features.iter().filter_map(|feature| feature.results());
    pages.filter_map(|page| resolve(&page)).collect()
}

/// Lets the feature that has this page look for a phrase.
pub(super) fn search(page: Tab, server: &str, phrase: &str, cx: &mut App) {
    if let Some(feature) = typed(page).and_then(|route| feature_for(&route)) {
        feature.search(server, phrase, cx);
    }
}

/// Lets all features look for more destinations. See [`Feature::look_up`].
pub(super) fn look_up(server: &str, phrase: &str, cx: &mut App) {
    let features = with(|registry| registry.features.clone());
    for feature in features {
        feature.look_up(server, phrase, cx);
    }
}

/// What all features still have on its way to this server. See [`Feature::busy`].
pub fn busy(server: &str, cx: &App) -> Vec<SharedString> {
    let features = with(|registry| registry.features.clone());
    let busy = features.iter().filter_map(|it| it.busy(server, cx));
    busy.collect()
}

/// The homes of registered features, and the destinations they add to Jump on this server.
pub(super) fn destinations(server: &str, cx: &App) -> Vec<(SharedString, Tab)> {
    let features = with(|registry| registry.features.clone());
    let mut all = Vec::new();
    for feature in features {
        let manifest = feature.manifest();
        let home = Route::home(manifest.id).ok();
        let entries = home.map(|route| (manifest.name.into(), route));
        for (label, route) in entries.into_iter().chain(feature.destinations(server, cx)) {
            all.extend(resolve(&route).map(|tab| (label, tab)));
        }
    }
    all
}

/// Opens the screen for a tab on a registered feature's route.
pub(super) fn open(
    route: Tab,
    tab: Tab,
    server: usize,
    mount: u64,
    cx: &mut Context<Shell>,
) -> Option<Rc<dyn Screen>> {
    let entry = typed(route)?;
    let feature = feature_for(&entry)?;
    let host = Host {
        shell: cx.weak_entity(),
        server,
        tab,
        mount,
    };
    Some(feature.open(&entry, host, cx))
}

impl Shell {
    /// The name of an open tab.
    pub(super) fn tab_title(&self, tab: Tab) -> SharedString {
        let own = self.views.titles.get(&tab).cloned();
        own.unwrap_or_else(|| title_of(self.views.routes[&tab]))
    }

    /// Whether this server has the sample behind a destination. A live server
    /// has none, and a registered feature replaces its own.
    pub(super) fn has_sample(&self, route: Tab, cx: &App) -> bool {
        typed(route).is_none() && current(route) == route && !self.server_info(cx).live
    }

    /// The screen for a tab, or `None` for a sample screen. A live server has
    /// no sample screens, so what isn't registered yet says so.
    pub(super) fn open_screen(
        &mut self,
        route: Tab,
        tab: Tab,
        cx: &mut Context<Self>,
    ) -> Option<Rc<dyn Screen>> {
        self.views.mounted += 1;
        let mount = self.views.mounted;
        self.views.mounts.insert(tab, mount);
        let _lent = self.lend(route, "Feature::open", cx);
        if let Some(screen) = open(route, tab, self.server, mount, cx) {
            return Some(screen);
        }
        self.server_info(cx).live.then(|| {
            let host = Host {
                shell: cx.weak_entity(),
                server: self.server,
                tab,
                mount,
            };
            let focus = cx.focus_handle().tab_stop(true);
            Rc::new(Unavailable(cx.new(|_| UnavailableView { host, focus }))) as Rc<dyn Screen>
        })
    }
}

struct Unavailable(Entity<UnavailableView>);
struct UnavailableView {
    host: Host,
    focus: FocusHandle,
}
impl Screen for Unavailable {
    fn revision(&self, _: &App) -> u64 {
        0
    }
    fn view(&self) -> AnyView {
        self.0.clone().into()
    }
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.0.read(cx).focus.clone()
    }
}
impl Render for UnavailableView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        const MESSAGE: &str = "This isn’t available on this server yet.";
        let colors = self.host.colors(cx);
        col()
            .id("unavailable")
            .stable(self.host.control_id("unavailable"))
            .track_focus(&self.focus)
            .role(Role::Group)
            .aria_label(MESSAGE)
            .focus_visible(|x| x.shadow(ring(colors)))
            .size_full()
            .items_center()
            .justify_center()
            .text_color(c(colors.text_muted))
            .child(MESSAGE)
    }
}

const NOT_OPENED: &str = "Aulora didn’t open this, because the address isn’t that of a web page.";

/// Opens a web or mail link in the browser, and says whether it did. Anything else could start a
/// program: on Windows the address goes to `ShellExecute`. **The app opens nothing in another way,**
/// which `nothing_goes_around_the_last_gate` checks.
pub fn open_external(url: &str, cx: &App) -> bool {
    let opens = external(url);
    if opens {
        cx.open_url(url);
    }
    opens
}

/// Whether the browser or mail app may open this address.
fn external(url: &str) -> bool {
    // Openers don't agree about `\`, and Windows puts the text between quotes into a command.
    let is_odd = |c: char| c.is_control() || c.is_whitespace() || matches!(c, '\\' | '"');
    let Some((scheme, rest)) = url.split_once(':').filter(|_| !url.contains(is_odd)) else {
        return false;
    };
    let is = |known: &str| scheme.eq_ignore_ascii_case(known);
    let has_host = rest
        .strip_prefix("//")
        .is_some_and(|rest| rest.starts_with(|c: char| c != '/'));
    is("mailto") || (has_host && (is("https") || is("http")))
}

/// Why a link did not open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkError {
    /// No profile for this server is signed in here.
    UnknownServer,
    /// This version has no such feature or kind of object.
    UnknownRoute,
}

impl Shell {
    /// Whether a tab in this window already shows the link's destination, so
    /// that the app can raise the right window.
    pub fn shows(&self, link: &Link, cx: &App) -> bool {
        let Some(route) = resolve(&link.route) else {
            return false;
        };
        let index = self.server_index(&link.server, cx);
        let workspace = match index {
            Some(server) if server == self.server => Some(&self.workspace),
            Some(server) => self.sessions.get(&server).map(|it| &it.workspace),
            None => None,
        };
        let empty = index == Some(self.server) && self.detached;
        workspace.filter(|_| !empty).is_some_and(|workspace| {
            self.views
                .routes
                .iter()
                .any(|(tab, it)| *it == route && workspace.root().owner(*tab).is_some())
        })
    }

    /// Opens a link's destination: in the tab that shows it if there is one,
    /// also on another server, or else in a new tab.
    pub fn follow_link(
        &mut self,
        link: &Link,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), LinkError> {
        let index = self.server_index(&link.server, cx);
        let server = index.ok_or(LinkError::UnknownServer);
        let route = resolve(&link.route).ok_or(LinkError::UnknownRoute);
        let (server, route) = match (server, route) {
            (Ok(server), Ok(route)) => (server, route),
            (Err(error), _) | (_, Err(error)) => {
                self.announce(
                    match error {
                        LinkError::UnknownServer => "That link is for a server you haven’t added",
                        LinkError::UnknownRoute => "This version of Aulora can’t open that link",
                    },
                    cx,
                );
                return Err(error);
            }
        };
        self.dismiss(w, cx);
        self.switch_server(server, w, cx);
        self.visit(route, false, false, false, w, cx);
        if let Some(at) = &link.at {
            self.show_place(self.workspace.current().active(), at, cx);
        }
        Ok(())
    }

    pub(super) fn show_place(&mut self, tab: Tab, at: &str, cx: &mut Context<Self>) {
        if let Some(screen) = self.views.screens.get(&tab).cloned() {
            let _lent = self.lend(self.views.routes[&tab], "Screen::show", cx);
            screen.show(at, cx);
        } else if let Some(timeline) = self.views.timelines.get(&tab)
            && let Ok(id) = at.parse::<usize>()
            && let Some(index) = self.messages.iter().position(|m| m.id == id)
        {
            timeline.list.scroll_to(ListOffset {
                item_ix: index,
                offset_in_item: px(0.),
            });
            cx.notify();
        }
    }

    /// The place to come back to after a restart.
    pub(super) fn screen_anchor(&self, tab: Tab, cx: &App) -> Option<String> {
        let anchor = self.views.screens.get(&tab)?.anchor(cx)?;
        valid_id(&anchor).then_some(anchor)
    }

    /// Copies the link that opens the tab's destination.
    pub(super) fn copy_link(&mut self, tab: Tab, cx: &mut Context<Self>) {
        let route = self.views.routes.get(&tab).copied().and_then(route_of);
        let code = self.server_info(cx).id.clone();
        let Some(link) = route.and_then(|route| Link::new(&code, route, None).ok()) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(link.to_string()));
        self.announce("Link copied", cx);
    }
}

#[cfg(test)]
mod tests;
