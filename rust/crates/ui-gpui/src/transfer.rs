//! Moves a tab into another open window, by dragging or by command.
//!
//! A platform sends every move and the release of a drag to the window it
//! started in, also over another window. [`watch`] passes them on to the window
//! underneath, so its own drop targets answer. Wayland never says where windows
//! are. There, the pointer enters the window underneath right after the
//! release, and the target it enters takes the tab.
//!
//! A tab that is let go outside of every window gets one of its own.
//!
//! Only offline windows that share drafts trade tabs. Live and diagnostic
//! windows never join such a group.
use super::*;
mod forms;
#[cfg(target_os = "macos")]
mod pointer;
#[cfg(target_os = "windows")]
#[path = "transfer/pointer_windows.rs"]
mod pointer;
pub(crate) use forms::Form;
use std::time::Duration;

/// Why a tab can't leave its window.
pub(super) const STUCK: &str = "This tab has unsaved work that can’t move. Save it first";
pub(super) const REFUSED: &str = "The other window couldn’t take this tab. It’s still here";

/// How long a tab let go on Wayland waits for the pointer to enter a window.
const HANDOVER: Duration = Duration::from_millis(200);
/// Outside every window, so that one no longer shows a drag that left it.
const AWAY: Point<Pixels> = point(px(-10_000.), px(-10_000.));

/// Tab ids are local to a window, and can coincide across windows.
#[derive(Clone)]
pub(super) struct DragTab {
    pub source: WeakEntity<Shell>,
    pub window: AnyWindowHandle,
    pub server: usize,
    pub tab: Tab,
}

impl DragTab {
    /// Whether the tab is still where the drag found it and `target` can take
    /// it. Neither shell may be updating.
    fn fits(&self, target: &WeakEntity<Shell>, landing: Landing, cx: &App) -> bool {
        let (Some(source), Some(target)) = (self.source.upgrade(), target.upgrade()) else {
            return false;
        };
        let from = source.read(cx);
        let local = source == target;
        let destination = target.read(cx);
        if let Landing::Split(pane, _) = landing {
            let available = if local {
                from.split_slot(self.tab, pane)
            } else {
                destination.free_pane()
            };
            if available.is_none() {
                return false;
            }
        }
        if let Landing::Merge(pane) = landing
            && local
            && from.workspace.root().owner(self.tab) == Some(pane)
        {
            return false;
        }
        from.holds(self)
            && (local
                || from.can_give(self.tab, cx)
                    && !from.stuck_in(self.tab, cx)
                    && destination.shares_server(from))
    }
}

/// Where a tab lands in the window that takes it.
#[derive(Clone, Copy)]
pub(super) enum Landing {
    At(Pane, usize),
    Split(Pane, bool),
    /// After the other tabs of a pane, unless the tab is in it already.
    Merge(Pane),
    /// Next to the active tab.
    Beside,
}

/// GPUI shows the value of a drag only to its drop targets, so keep a copy.
#[derive(Default)]
struct Dragging(Option<Carry>);
impl Global for Dragging {}

struct Carry {
    tab: DragTab,
    over: Option<AnyWindowHandle>,
    /// Set once the tab was let go and waits for the pointer to enter a window.
    expiry: Option<Task<()>>,
}

/// What a tab takes along. Drafts and messages are already shared.
struct Cargo {
    form: Option<Form>,
    route: Tab,
    hidden: bool,
    collapsed: Vec<&'static str>,
    history: Option<(Vec<Tab>, Vec<Tab>)>,
    scroll: Option<Scroll>,
}

pub(super) enum Scroll {
    /// A Design message by its ID, and the offset within it.
    Message(usize, Pixels),
    Row(ListOffset),
    Page(Point<Pixels>),
    /// A place in a registered feature's screen.
    Anchor(String),
}

/// The other windows with a shell, in a stable order.
fn others(here: AnyWindowHandle, cx: &App) -> Vec<AnyWindowHandle> {
    let mut windows = cx.windows();
    windows.retain(|window| *window != here && window.downcast::<Shell>().is_some());
    windows
}

fn inside(at: Point<Pixels>, w: &Window) -> bool {
    Bounds::new(Point::default(), w.viewport_size()).contains(&at)
}

/// Dispatches an event to a window other than the one being updated.
fn forward(to: AnyWindowHandle, event: PlatformInput, cx: &mut App) {
    let _ = to.update(cx, |_, w, cx| {
        w.dispatch_event(event, cx);
    });
    // The other window's handlers must not end the dispatch in this one.
    cx.propagate();
}

/// Draws every window without the drag and its drop targets.
fn refresh(cx: &mut App) {
    for window in cx.windows() {
        if window.downcast::<Shell>().is_some() {
            let _ = window.update(cx, |_, w, _| w.refresh());
        }
    }
}

fn finish(cx: &mut App) {
    cx.default_global::<Dragging>().0 = None;
    refresh(cx);
}

/// Lets go of a tab or a card where it came from. False if nothing is dragged.
pub(super) fn cancel(w: &mut Window, cx: &mut App) -> bool {
    let dragged = cx.stop_active_drag(w);
    if dragged {
        // The shell is being updated, and every window shows the drag.
        cx.defer(finish);
    }
    dragged
}

/// Call when GPUI starts dragging `tab`.
pub(super) fn begin(tab: &DragTab, cx: &mut App) {
    let shared = |shell: Entity<Shell>| shell.read(cx).shared_chat.is_some();
    if !tab.source.upgrade().is_some_and(shared) {
        return;
    }
    let here = tab.window;
    cx.default_global::<Dragging>().0 = Some(Carry {
        tab: tab.clone(),
        over: None,
        expiry: None,
    });
    // GPUI draws the dragged tab at the last pointer position of any window
    // that redraws. Move it out of the others, which also shows their edges
    // as drop targets.
    cx.defer(move |cx| {
        for window in others(here, cx) {
            let away = MouseMoveEvent {
                position: AWAY,
                pressed_button: Some(MouseButton::Left),
                ..Default::default()
            };
            forward(window, PlatformInput::MouseMove(away), cx);
        }
    });
}

/// Draw this once in each window that shares its chat.
pub(super) fn watch() -> impl IntoElement {
    let listen = |_, _, w: &mut Window, _: &mut App| {
        w.on_mouse_event(|event: &MouseMoveEvent, phase, w, cx| {
            if phase == DispatchPhase::Capture {
                moved(event, w, cx)
            }
        });
        w.on_mouse_event(|event: &MouseUpEvent, phase, w, cx| {
            if phase == DispatchPhase::Capture {
                released(event, w, cx)
            }
        });
    };
    canvas(|_, _, _| (), listen).absolute().size_0()
}

fn moved(event: &MouseMoveEvent, w: &Window, cx: &mut App) {
    let Some(carry) = cx.try_global::<Dragging>().and_then(|d| d.0.as_ref()) else {
        return;
    };
    if carry.expiry.is_some() {
        // A drop target under the pointer claims the tab before this runs.
        if inside(event.position, w) {
            cx.defer(finish);
        }
        return;
    }
    if carry.tab.window != w.window_handle() {
        return;
    }
    let before = carry.over;
    if !cx.has_active_drag() {
        cx.defer(finish);
        return;
    }
    let under = match beneath(event.position, w, cx) {
        Beneath::Window(window, at) => Some((window, at)),
        Beneath::Nothing | Beneath::Unclear => None,
    };
    let over = under.map(|(window, _)| window);
    if let Some(carry) = &mut cx.default_global::<Dragging>().0 {
        carry.over = over;
    }
    let left = before
        .filter(|_| before != over)
        .map(|window| (window, AWAY));
    for (window, position) in left.into_iter().chain(under) {
        let event = MouseMoveEvent {
            position,
            ..event.clone()
        };
        forward(window, PlatformInput::MouseMove(event), cx);
    }
}

fn released(event: &MouseUpEvent, w: &Window, cx: &mut App) {
    let here = w.window_handle();
    let ours = |carry: &&Carry| carry.tab.window == here && carry.expiry.is_none();
    let carry = cx.try_global::<Dragging>().and_then(|d| d.0.as_ref());
    let Some(tab) = carry.filter(ours).map(|carry| carry.tab.clone()) else {
        return;
    };
    let dropped = cx.has_active_drag() && event.button == MouseButton::Left;
    let outside = !inside(event.position, w);
    if dropped
        && outside
        && let Some(source) = tab.source.upgrade()
        && source.read(cx).stuck_in(tab.tab, cx)
    {
        source.update(cx, |shell, cx| shell.announce(STUCK, cx));
        return cx.defer(finish);
    }
    if dropped && hides_places(cx) && outside {
        return await_entry(tab, cx);
    }
    if dropped {
        match beneath(event.position, w, cx) {
            Beneath::Window(window, position) => {
                let event = MouseUpEvent {
                    position,
                    ..event.clone()
                };
                forward(window, PlatformInput::MouseUp(event), cx);
            }
            Beneath::Nothing if outside => detach(tab, cx),
            Beneath::Nothing | Beneath::Unclear => {}
        }
    }
    cx.defer(finish);
}

/// Gives a tab a window of its own, once no window is updating.
fn detach(drag: DragTab, cx: &mut App) {
    // Now, because the pointer goes on.
    let display = dropped_on();
    cx.defer(move |cx| {
        if let Some(source) = drag.source.upgrade() {
            source.update(cx, |shell, cx| {
                if shell.holds(&drag) {
                    shell.detach_to(drag.tab, display, cx);
                }
            });
        }
    });
}

/// The display that a tab was let go on. X11 has one for all monitors, and
/// Wayland doesn't say.
fn dropped_on() -> Option<DisplayId> {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        pointer::display()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        None
    }
}

fn hides_places(cx: &App) -> bool {
    cx.compositor_name() == "Wayland"
}

/// A window that claims the tab in time also drops this wait.
fn await_entry(tab: DragTab, cx: &mut App) {
    let alone = tab.clone();
    let expiry = cx.spawn(async move |cx| {
        cx.background_executor().timer(HANDOVER).await;
        cx.update(|cx| {
            detach(alone, cx);
            cx.defer(finish);
        });
    });
    cx.default_global::<Dragging>().0 = Some(Carry {
        tab,
        over: None,
        expiry: Some(expiry),
    });
}

/// Takes the tab that was let go just before the pointer entered this window.
fn claim(w: &Window, cx: &mut App) -> Option<DragTab> {
    let carry = cx.try_global::<Dragging>()?.0.as_ref()?;
    if carry.expiry.is_none() || carry.tab.window == w.window_handle() {
        return None;
    }
    let tab = carry.tab.clone();
    cx.defer(finish);
    cx.default_global::<Dragging>().0 = None;
    Some(tab)
}

/// What of ours is at a position outside or below this window.
#[derive(Debug, PartialEq)]
enum Beneath {
    /// The window in front there, and the position in its coordinates.
    Window(AnyWindowHandle, Point<Pixels>),
    /// None of our other windows, though perhaps this one.
    Nothing,
    /// Several, and the platform doesn't say which is in front.
    Unclear,
}

/// A position on screen, in device pixels, in another window's coordinates.
/// `None` where the platform can't compare the two.
fn seen_from(
    w: &Window,
    screen: Point<Pixels>,
    display: Option<DisplayId>,
    cx: &App,
) -> Option<Point<Pixels>> {
    #[cfg(target_os = "macos")]
    if let Some(at) = pointer::seen_from(w) {
        return Some(at);
    }
    // macOS counts from the corner of each display.
    let comparable =
        !cfg!(target_os = "macos") || w.display(cx).map(|display| display.id()) == display;
    comparable.then(|| screen * w.scale_factor().recip() - w.bounds().origin)
}

fn beneath(at: Point<Pixels>, w: &Window, cx: &mut App) -> Beneath {
    if hides_places(cx) {
        return Beneath::Nothing;
    }
    let here = w.window_handle();
    // Windows can scale each display differently. Its origins are only
    // comparable in device pixels.
    let screen = (w.bounds().origin + at) * w.scale_factor();
    let display = w.display(cx).map(|display| display.id());
    let mut hits = Vec::new();
    for window in others(here, cx) {
        let hit = window.update(cx, |_, w, cx| {
            let at = seen_from(w, screen, display, cx)?;
            (w.visibility().is_visible() && inside(at, w)).then_some(at)
        });
        if let Ok(Some(at)) = hit {
            hits.push((window, at));
        }
    }
    if hits.is_empty() {
        return Beneath::Nothing;
    }
    let own = inside(at, w);
    let front = cx.window_stack().and_then(|stack| {
        stack
            .into_iter()
            .find(|window| own && *window == here || hits.iter().any(|(hit, _)| hit == window))
    });
    let hit = match front {
        Some(front) if front == here => return Beneath::Nothing,
        Some(front) => hits.into_iter().find(|(window, _)| *window == front),
        // Without an order, the press put this window in front, and dropping
        // on one of several others would be a guess.
        None if own => return Beneath::Nothing,
        None if hits.len() == 1 => hits.pop(),
        None => None,
    };
    hit.map_or(Beneath::Unclear, |(window, at)| Beneath::Window(window, at))
}

/// Makes an element take tabs from its own window and from others.
pub(super) fn accept(target: Control, landing: Landing, cx: &Context<Shell>) -> Control {
    let shell = cx.weak_entity();
    let entered = shell.clone();
    target
        .can_drop(move |drag, _, cx| {
            drag.downcast_ref::<DragTab>()
                .is_some_and(|drag| drag.fits(&shell, landing, cx))
        })
        .on_drop(
            cx.listener(move |this, drag: &DragTab, w, cx| this.drop_tab(drag, landing, w, cx)),
        )
        .on_mouse_move(move |_, w, cx| {
            if let Some(drag) = claim(w, cx) {
                let _ = entered.update(cx, |this, cx| this.drop_tab(&drag, landing, w, cx));
            }
        })
}

/// Moves the tab in one step, once neither window is updating. The source only
/// lets go of a tab the other window has taken.
fn transfer(drag: &DragTab, to: AnyWindowHandle, landing: Landing, cx: &mut App) {
    let _ = drag.window.update(cx, |_, from, cx| {
        let Some(source) = drag.source.upgrade() else {
            return;
        };
        let taken = to.update(cx, |root, w, cx| {
            let target = root.downcast::<Shell>().ok()?;
            if !drag.fits(&target.downgrade(), landing, cx) {
                return None;
            }
            let cargo = source.read(cx).pack(drag.tab, cx);
            let taken = target.update(cx, |target, cx| target.unpack(cargo, landing, w, cx));
            if taken {
                w.activate_window();
            }
            Some(taken)
        });
        source.update(cx, |source, cx| match taken {
            Ok(Some(true)) => source.command(Command::MovedOut(drag.tab), from, cx),
            Ok(Some(false)) => source.announce(REFUSED, cx),
            // It has changed or gone since the drop.
            Ok(None) | Err(_) => {}
        });
    });
}

impl Shell {
    fn has_tab(&self, tab: Tab) -> bool {
        !self.detached && self.workspace.root().owner(tab).is_some()
    }

    fn holds(&self, drag: &DragTab) -> bool {
        self.server == drag.server && self.has_tab(drag.tab)
    }

    /// Text still being composed has no draft to share yet.
    fn can_give(&self, tab: Tab, cx: &App) -> bool {
        self.has_tab(tab) && !self.move_pending && !self.composing_in(tab, cx)
    }

    fn shares_server(&self, other: &Shell) -> bool {
        self.shared_chat.is_some()
            && self.shared_chat == other.shared_chat
            && self.server == other.server
    }

    /// The window [`Self::move_to_next_window`] would use. `None` if no other
    /// one shows this server or the active tab can't move now.
    pub(super) fn next_window(&self, w: &Window, cx: &App) -> Option<AnyWindowHandle> {
        if !self.can_give(self.workspace.current().active(), cx) {
            return None;
        }
        let here = w.window_handle();
        let mut windows = cx.windows();
        let index = windows.iter().position(|window| *window == here)?;
        windows.rotate_left(index);
        windows.into_iter().skip(1).find(|window| {
            window
                .downcast::<Shell>()
                .and_then(|window| window.read(cx).ok())
                .is_some_and(|other| other.shares_server(self))
        })
    }

    /// The keyboard's way to do what dragging does. The tab opens next to the
    /// active one there and takes focus, so repeating this moves it further.
    pub(super) fn move_to_next_window(&mut self, w: &Window, cx: &mut Context<Self>) {
        let Some(to) = self.next_window(w, cx) else {
            return;
        };
        if self.stuck_in(self.workspace.current().active(), cx) {
            return self.announce(STUCK, cx);
        }
        let drag = DragTab {
            source: cx.weak_entity(),
            window: w.window_handle(),
            server: self.server,
            tab: self.workspace.current().active(),
        };
        cx.defer(move |cx| transfer(&drag, to, Landing::Beside, cx));
    }

    fn drop_tab(
        &mut self,
        drag: &DragTab,
        landing: Landing,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if drag.source != cx.weak_entity() {
            let (drag, to) = (drag.clone(), w.window_handle());
            cx.defer(move |cx| transfer(&drag, to, landing, cx));
        } else if self.holds(drag) {
            match landing {
                Landing::At(pane, index) => {
                    self.command(Command::Move(drag.tab, pane, index), w, cx)
                }
                Landing::Split(pane, before) => self.split_tab(drag.tab, pane, before, w, cx),
                Landing::Merge(pane) => self.merge_tab(drag.tab, pane, w, cx),
                Landing::Beside => {}
            }
        }
    }

    fn pack(&self, tab: Tab, cx: &App) -> Cargo {
        let views = &self.views;
        Cargo {
            form: self.form(tab, cx),
            route: views.routes[&tab],
            hidden: views.hidden.contains(&tab),
            collapsed: views
                .collapsed
                .iter()
                .filter(|(owner, _)| *owner == tab)
                .map(|(_, group)| *group)
                .collect(),
            history: views.history.get(&tab).cloned(),
            scroll: self.scroll_of(tab, cx),
        }
    }

    /// `None` at the newest message, so that the tab keeps following it.
    pub(super) fn scroll_of(&self, tab: Tab, cx: &App) -> Option<Scroll> {
        let views = &self.views;
        if views.screens.contains_key(&tab) {
            return self.screen_anchor(tab, cx).map(Scroll::Anchor);
        }
        match views.routes[&tab] {
            DESIGN => {
                let top = views.timelines.get(&tab)?.list.logical_scroll_top();
                let message = self.design_message(top.item_ix)?;
                Some(Scroll::Message(message.id, top.offset_in_item))
            }
            ROADMAP => Some(Scroll::Page(views.papers.get(&tab)?.scroll.offset())),
            route => {
                let editor = views.editors.get(&tab).filter(|e| e.draft.1 == route)?;
                let list = editor.local_list.as_ref()?;
                let top = list.logical_scroll_top();
                (top.item_ix < list.item_count()).then_some(Scroll::Row(top))
            }
        }
    }

    pub(super) fn scroll_like(&self, tab: Tab, scroll: Scroll, cx: &mut Context<Self>) {
        match scroll {
            Scroll::Anchor(anchor) => {
                if let Some(screen) = self.views.screens.get(&tab) {
                    let _lent = self.lend(self.views.routes[&tab], "Screen::show", cx);
                    screen.show(&anchor, cx);
                }
            }
            Scroll::Message(id, offset_in_item) => {
                let index = self
                    .messages
                    .iter()
                    .chain(&self.design_tail[self.server])
                    .position(|message| message.id == id);
                if let (Some(item_ix), Some(timeline)) = (index, self.views.timelines.get(&tab)) {
                    timeline.list.scroll_to(ListOffset {
                        item_ix,
                        offset_in_item,
                    });
                }
            }
            Scroll::Row(top) => {
                let editor = self.views.editors.get(&tab);
                if let Some(list) = editor.and_then(|editor| editor.local_list.as_ref()) {
                    list.scroll_to(top);
                }
            }
            Scroll::Page(offset) => {
                if let Some(paper) = self.views.papers.get(&tab) {
                    paper.scroll.set_offset(offset);
                }
            }
        }
    }

    fn unload(&mut self, tab: Tab, cargo: Cargo, cx: &mut Context<Self>) {
        if let Some(form) = cargo.form {
            self.apply_form(tab, &form, cx);
        }
        if cargo.hidden {
            self.views.hidden.insert(tab);
        } else {
            self.views.hidden.remove(&tab);
        }
        let groups = cargo.collapsed.into_iter().map(|group| (tab, group));
        self.views.collapsed.extend(groups);
        if let Some(history) = cargo.history {
            self.views.history.insert(tab, history);
        }
        if let Some(scroll) = cargo.scroll {
            self.scroll_like(tab, scroll, cx);
        }
    }

    /// Whether a tab here shows what another one showed, with the same input.
    /// Only then may the other one go.
    pub(super) fn accepts(&self, tab: Tab, route: Tab, form: &Option<Form>, cx: &App) -> bool {
        self.views.routes.get(&tab) == Some(&route) && self.form(tab, cx) == *form
    }

    /// Call it before the window closes. [`Self::take_over`] goes back there.
    pub fn rest(&mut self, w: &Window, cx: &App) {
        self.rested = w.focused(cx);
    }

    /// Goes on where a window that closed to the tray or the Dock left off:
    /// its servers, tabs and closed tabs, with what was typed into them. Call
    /// this after [`Self::join_desktop`] with the same shell, which brings the
    /// call and the drafts. Returns the work that a new screen refused, in words, each with the ID of
    /// its server.
    /// What can't move at all isn't in it, nor what someone has let go: closing
    /// the window asked about both.
    #[must_use]
    pub fn take_over(
        &mut self,
        parked: &Entity<Shell>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<(SharedString, SharedString)> {
        let old = parked.read(cx);
        let pack = |(server, tab): (usize, Tab)| {
            let mut cargo = old.pack(tab, cx);
            // Rows are counted for the server on screen. The layout has the
            // others' places.
            if server != old.server && matches!(cargo.scroll, Some(Scroll::Message(..))) {
                cargo.scroll = None;
            }
            if old.let_go.contains(&old.work_in(server, tab, cx)) {
                cargo.form = None;
                return (None, cargo);
            }
            let moves = old.unsaved_in(tab, cx) && !old.stuck_in(tab, cx);
            let words = moves.then(|| old.work_in_words(tab, cx)).flatten();
            let id = old.profile.read(cx).at(server);
            (id.map(|own| own.id.clone()).zip(words), cargo)
        };
        let cargo: Vec<_> = old.open_tabs().into_iter().map(pack).collect();
        let part = |(_, tab): (usize, Tab)| {
            let screen = old.views.screens.get(&tab)?;
            screen.part(old.rested.as_ref(), cx)
        };
        let parts: Vec<_> = old.open_tabs().into_iter().map(part).collect();
        let (layout, waiting) = (old.window_layout(cx), old.absent.clone());
        if !layout.is_some_and(|layout| self.apply_layout(&layout, usize::MAX, w, cx)) {
            return cargo.into_iter().filter_map(|(words, _)| words).collect();
        }
        self.views.closed = parked.update(cx, |old, _| std::mem::take(&mut old.views.closed));
        // One layout, so both have their tabs in the same order.
        let tabs = self.open_tabs();
        let same = tabs.len() == cargo.len();
        let mut refused = vec![];
        for (i, (words, cargo)) in cargo.into_iter().enumerate() {
            let (route, form) = (cargo.route, cargo.form.clone());
            let tab = tabs.get(i).filter(|_| same).map(|(_, tab)| *tab);
            let tab = tab.filter(|tab| self.views.routes[tab] == route);
            if let Some(tab) = tab {
                self.unload(tab, cargo, cx);
                let screen = self.views.screens.get(&tab).cloned();
                if let (Some(screen), Some(part)) = (screen, &parts[i]) {
                    screen.come_back(part, cx);
                }
            }
            if !tab.is_some_and(|tab| self.accepts(tab, route, &form, cx)) {
                refused.extend(words);
            }
        }
        // Only now, since these can open more tabs.
        self.absent = waiting;
        self.follow_profile(cx);
        cx.notify();
        refused
    }

    /// Opens a tab from another window. False leaves this one's tabs alone.
    fn unpack(
        &mut self,
        cargo: Cargo,
        landing: Landing,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.dismiss(w, cx);
        let landing = match landing {
            Landing::Merge(pane) => {
                let end = self.workspace.root().leaf(pane).map(|it| it.tabs().len());
                Landing::At(pane, end.unwrap_or_default())
            }
            landing => landing,
        };
        let tab = match landing {
            Landing::At(pane, index) if !self.detached => {
                if self.workspace.root().leaf(pane).is_none() {
                    return false;
                }
                let tab = self.allocate(cargo.route, cx);
                self.workspace.activate(pane, tab);
                self.workspace.move_tab(tab, pane, index);
                tab
            }
            Landing::Split(pane, before) if !self.detached => {
                let Some(new) = self.free_pane() else {
                    return false;
                };
                if self.workspace.root().leaf(pane).is_none() {
                    return false;
                }
                let tab = self.allocate(cargo.route, cx);
                self.workspace.split_leaf(
                    pane,
                    new,
                    tab,
                    Axis::Horizontal,
                    self.saved_ratio,
                    before,
                );
                tab
            }
            _ => {
                self.visit(cargo.route, false, true, false, w, cx);
                self.workspace.current().active()
            }
        };
        let (route, form) = (cargo.route, cargo.form.clone());
        self.unload(tab, cargo, cx);
        if !self.accepts(tab, route, &form, cx) {
            self.command(Command::MovedOut(tab), w, cx);
            return false;
        }
        // As in one window, a dropped tab gets the focus itself.
        let select = match landing {
            Landing::Beside => Command::Activate(tab),
            _ => Command::SelectTab(tab),
        };
        self.command(select, w, cx);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    const WIDTH: f32 = 1440.;
    /// The second window's left edge, seen from the first.
    const SECOND: f32 = 1500.;

    struct Side {
        view: VisualTestContext,
        shell: Entity<Shell>,
    }
    impl Side {
        fn change<R>(
            &mut self,
            f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> R,
        ) -> R {
            let shell = self.shell.clone();
            let result = self
                .view
                .update(|w, cx| shell.update(cx, |s, cx| f(s, w, cx)));
            self.view.run_until_parked();
            result
        }
        /// Every tab that asks for a window of its own from now on.
        fn requests(&mut self) -> Rc<RefCell<Vec<MoveToWindow>>> {
            let asked = Rc::new(RefCell::new(vec![]));
            let slot = asked.clone();
            let shell = self.shell.clone();
            self.view.update(|_, cx| {
                cx.subscribe(&shell, move |_, request: &MoveToWindow, _| {
                    slot.borrow_mut().push(request.clone())
                })
                .detach()
            });
            asked
        }
        fn routes(&mut self, pane: Pane) -> Vec<Tab> {
            self.change(|s, _, _| {
                let leaf = s.workspace.root().leaf(pane).unwrap();
                leaf.tabs().iter().map(|tab| s.views.routes[tab]).collect()
            })
        }
        fn active(&mut self) -> (Pane, Tab) {
            self.change(|s, _, _| {
                let leaf = s.workspace.current();
                (leaf.id, s.views.routes[&leaf.active()])
            })
        }
        fn hold(&mut self, from: Point<Pixels>) {
            let plain = Modifiers::default();
            self.view
                .simulate_mouse_down(from, MouseButton::Left, plain);
            self.view
                .simulate_mouse_move(from + at(20., 0.), MouseButton::Left, plain);
        }
        fn let_go(&mut self, to: Point<Pixels>) {
            let plain = Modifiers::default();
            self.view.simulate_mouse_move(to, MouseButton::Left, plain);
            self.view.simulate_mouse_up(to, MouseButton::Left, plain);
        }
        fn drag(&mut self, from: Point<Pixels>, to: Point<Pixels>) {
            self.hold(from);
            self.let_go(to);
        }
    }
    fn at(x: f32, y: f32) -> Point<Pixels> {
        point(px(x), px(y))
    }

    /// Two windows side by side that share drafts.
    fn pair() -> (Side, Side) {
        let (view, shell) = crate::tests::shell();
        let mut first = Side { view, shell };
        first.change(|s, _, cx| s.join_desktop(None, cx));
        let peer = first.shell.clone();
        let opened = Rc::new(Cell::new(None));
        let slot = opened.clone();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                at(SECOND, 0.),
                size(px(WIDTH), px(900.)),
            ))),
            ..Default::default()
        };
        first.view.update(|_, cx| {
            cx.open_window(options, move |w, cx| {
                let shell = cx.new(|cx| Shell::new(w, cx));
                shell.update(cx, |s, cx| s.join_desktop(Some(&peer), cx));
                slot.set(Some((w.window_handle(), shell.clone())));
                shell
            })
            .detach()
        });
        first.view.run_until_parked();
        let (window, shell) = opened.take().unwrap();
        let view = VisualTestContext::from_window(window, &first.view.cx);
        (first, Side { view, shell })
    }

    #[test]
    fn dragging_between_windows_keeps_what_the_tab_showed() {
        let (mut first, mut second) = pair();
        first.change(|s, w, cx| {
            s.navigate(GENERAL, w, cx);
            s.views.hidden.insert(DESIGN);
            let field = s.editor(DESIGN).clone();
            field.update(cx, |f, cx| f.restore("map".into(), cx));
        });
        // The first tab of the second window's right pane.
        first.drag(at(110., 70.), at(SECOND + 930., 70.));
        assert_eq!(first.routes(CHAT), [BOARD, THEO, NOTES]);
        assert_eq!(second.routes(DRIVE), [GENERAL, ROADMAP, GUIDE]);
        assert_eq!(second.active(), (DRIVE, GENERAL));
        second.change(|s, w, cx| {
            let tab = s.workspace.current().active();
            assert_eq!(s.editor(tab).read(cx).content, "map");
            assert!(s.views.hidden.contains(&tab));
            assert!(s.views.tabs[&tab].is_focused(w));
            assert_eq!(s.views.history[&tab].0.last(), Some(&DESIGN));
        });

        first.change(|s, _, cx| {
            let board = s.views.boards.get_mut(&BOARD).unwrap();
            board.adding = Some(aulora_board::Column::Doing);
            board.fields()[1].update(cx, |f, cx| f.restore("Unfinished".into(), cx));
        });
        // An edge only takes tabs once the other window knows of the drag.
        first.drag(at(110., 70.), at(SECOND + WIDTH - 15., 400.));
        assert_eq!(first.routes(CHAT), [THEO, NOTES]);
        assert_eq!(second.active(), (Pane(2), BOARD));

        second.change(|s, _, cx| {
            let target = &s.views.boards[&s.workspace.current().active()];
            assert_eq!(target.adding, Some(aulora_board::Column::Doing));
            assert_eq!(target.fields()[1].read(cx).content, "Unfinished");
        });

        // Between the windows, nothing takes it, so it asks for its own.
        let asked = first.requests();
        first.drag(at(110., 70.), at(WIDTH + 30., 70.));
        assert_eq!(first.routes(CHAT), [THEO, NOTES]);
        let request = asked.take().pop().unwrap();
        assert!(request.layout.ends_with(" 0 L 0 0 1 2:false:::"));
        first.change(|s, w, cx| s.finish_move(&request, true, w, cx));
        assert_eq!(first.routes(CHAT), [NOTES]);
        // Let go inside its own window, it stays.
        first.drag(at(110., 70.), at(700., 500.));
        assert!(asked.take().is_empty());
        assert_eq!(first.routes(CHAT), [NOTES]);
        first.view.update(|_, cx| {
            assert!(!cx.has_active_drag());
            assert!(cx.global::<Dragging>().0.is_none());
        });
    }

    /// A screen that has work, and hands over what it is told to.
    struct Stubborn {
        gives: Option<&'static str>,
        keeps: bool,
    }
    struct Page {
        view: Entity<Blank>,
        focus: FocusHandle,
        draft: RefCell<Option<SharedString>>,
        keeps: bool,
    }
    thread_local! {
        /// Whether the pages hold unsaved work.
        static DIRTY: Cell<bool> = const { Cell::new(true) };
    }
    struct Blank;
    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            Empty
        }
    }
    impl features::Feature for Stubborn {
        fn manifest(&self) -> features::Manifest {
            features::Manifest {
                id: "stubborn",
                name: "Stubborn",
                glyph: "notes",
            }
        }
        fn title(&self, _: &aulora_workspace::Route) -> Option<SharedString> {
            Some("Stubborn".into())
        }
        fn open(
            &self,
            _: &aulora_workspace::Route,
            _: features::Host,
            cx: &mut App,
        ) -> Rc<dyn features::Screen> {
            Rc::new(Page {
                view: cx.new(|_| Blank),
                focus: cx.focus_handle(),
                draft: RefCell::new(self.gives.map(Into::into)),
                keeps: self.keeps,
            })
        }
    }
    impl features::Screen for Page {
        fn view(&self) -> AnyView {
            self.view.clone().into()
        }
        fn focus_handle(&self, _: &App) -> FocusHandle {
            self.focus.clone()
        }
        fn draft(&self, _: &App) -> Option<SharedString> {
            self.draft.borrow().clone()
        }
        fn restore_draft(&self, draft: &SharedString, _: &mut App) {
            let draft = if self.keeps {
                draft.clone()
            } else {
                "something else".into()
            };
            self.draft.replace(Some(draft));
        }
        fn unsaved(&self, _: &App) -> bool {
            DIRTY.get()
        }
        fn revision(&self, _: &App) -> u64 {
            u64::from(DIRTY.get())
        }
    }

    /// Opens the screen in the first window and says something in it.
    fn stubborn(gives: Option<&'static str>, keeps: bool) -> (Side, Side, Tab) {
        let (mut first, second) = pair();
        features::register(Stubborn { gives, keeps });
        let tab = first.change(|s, w, cx| {
            let route = features::resolve(&"stubborn".parse().unwrap()).unwrap();
            s.visit(route, false, false, false, w, cx);
            s.workspace.current().active()
        });
        (first, second, tab)
    }

    #[test]
    fn escape_leaves_a_dragged_tab_where_it_was() {
        let (mut first, mut second) = pair();
        let asked = first.requests();
        let before = (first.routes(CHAT), second.routes(DRIVE));
        for to in [at(SECOND + 930., 70.), at(WIDTH + 30., 70.)] {
            first.hold(at(110., 70.));
            let plain = Modifiers::default();
            first.view.simulate_mouse_move(to, MouseButton::Left, plain);
            first.view.update(|_, cx| assert!(cx.has_active_drag()));
            crate::tests::press(&mut first.view, "escape");
            first.view.update(|_, cx| {
                assert!(!cx.has_active_drag());
                assert!(cx.global::<Dragging>().0.is_none());
            });
            // The button is still down, and comes up somewhere else.
            first.let_go(to);
            assert_eq!((first.routes(CHAT), second.routes(DRIVE)), before);
            assert!(asked.take().is_empty());
        }
    }

    #[test]
    fn work_that_cannot_move_stays_where_it_is_on_every_way_out() {
        for (gives, keeps, said) in [
            // It has work and nothing to hand over.
            (None, true, STUCK),
            // The new screen doesn't take what it gets.
            (Some("half a thought"), false, REFUSED),
        ] {
            let (mut first, mut second, tab) = stubborn(gives, keeps);
            let before = second.change(|s, _, _| s.open_tabs());
            first.change(|s, w, cx| s.move_to_next_window(w, cx));
            first.change(|s, _, _| {
                assert!(s.workspace.root().owner(tab).is_some());
                assert_eq!(s.feedback.announcement, said);
            });
            assert_eq!(second.change(|s, _, _| s.open_tabs()), before);

            // Into a window of its own.
            let asked = first.requests();
            first.change(|s, _, cx| s.detach(tab, cx));
            let request = asked.take().pop();
            assert_eq!(request.is_some(), gives.is_some());
            if let Some(request) = request {
                second.change(|s, w, cx| {
                    assert!(s.restore_layout(&request.layout, w, cx));
                    assert!(!s.receive_move(&request, cx));
                });
                first.change(|s, w, cx| s.finish_move(&request, false, w, cx));
            }
            // Back from the tray, the old shell still has it.
            let (parked, view) = (first.shell.clone(), &mut first.view);
            let window = view.cx.open_window(size(px(WIDTH), px(900.)), Shell::new);
            window
                .update(&mut view.cx, |s, w, cx| {
                    s.join_desktop(Some(&parked), cx);
                    // Closing asked about what can't move, so only the other
                    // kind comes back.
                    let own = s.shown_server(cx).unwrap();
                    let refused = gives.map(|words| (own, SharedString::from(words)));
                    let refused: Vec<_> = refused.into_iter().collect();
                    assert_eq!(s.take_over(&parked, w, cx), refused);
                })
                .unwrap();
            first.change(|s, _, cx| {
                assert!(s.unsaved_in(tab, cx));
                assert_eq!(s.stuck(cx), gives.is_none());
            });
        }
    }

    /// What someone needs to enter it again.
    #[test]
    fn an_appointment_in_words_has_all_of_it() {
        let (mut first, _) = pair();
        first.change(|s, w, cx| {
            s.visit(CALENDAR, false, false, false, w, cx);
            let tab = s.workspace.current().active();
            let view = s.views.schedules.get_mut(&tab).unwrap();
            view.day = aulora_schedule::TODAY;
            view.length = 2;
            view.meeting = true;
            let texts = ["", "Pack the maps", "Boat house", "14:00"];
            for (field, text) in view.fields().into_iter().zip(texts) {
                field.update(cx, |f, cx| f.restore(text.into(), cx));
            }
            let day = aulora_schedule::TODAY;
            assert_eq!(
                s.work_in_words(tab, cx).unwrap(),
                format!("Pack the maps\nMeeting on {day}, 14:00, 2 h\nBoat house")
            );
        });
    }

    #[test]
    fn work_that_the_new_screen_confirms_moves() {
        let (mut first, mut second, tab) = stubborn(Some("half a thought"), true);
        first.change(|s, w, cx| s.move_to_next_window(w, cx));
        first.change(|s, _, _| assert!(s.workspace.root().owner(tab).is_none()));
        second.change(|s, _, cx| {
            let tab = s.workspace.current().active();
            let draft = s.views.screens[&tab].draft(cx);
            assert_eq!(draft.as_deref(), Some("half a thought"));
        });
    }

    #[test]
    fn every_window_shows_and_changes_the_same_call() {
        let (mut first, mut second) = pair();
        let label = |side: &mut Side| {
            let page = crate::tests::tree(&mut side.view);
            let nodes = crate::tests::manifest::controls(&page);
            nodes.get("Mute").map(|it| it["toggled"].to_string())
        };
        second.view.simulate_accessibility_activation();
        second.view.update(|w, cx| w.draw(cx).clear(cx));
        assert_eq!(label(&mut first), label(&mut second));
        second.change(|s, _, cx| s.call_key(true, cx));
        first.change(|s, _, cx| {
            assert!(s.call_state(cx).muted);
            // Only the window it was done in says so.
            assert_eq!(s.feedback.toast, None);
            s.call_command("leave-call", cx);
        });
        second.change(|s, _, cx| assert_eq!(s.call_state(cx), CallState::default()));
        assert_eq!((label(&mut first), label(&mut second)), (None, None));
        // Nor does a new window start another one.
        let window = first
            .view
            .cx
            .open_window(size(px(WIDTH), px(900.)), Shell::new);
        let peer = first.shell.clone();
        window
            .update(&mut first.view.cx, |s, _, cx| {
                s.join_desktop(Some(&peer), cx);
                assert!(!s.call_state(cx).active);
            })
            .unwrap();
    }

    #[test]
    fn the_apps_own_call_changes_only_when_the_app_says_so() {
        let (mut first, mut second) = pair();
        let asked = Rc::<RefCell<Vec<CallRequest>>>::default();
        let heard = asked.clone();
        let shell = first.shell.clone();
        first.view.update(|_, cx| {
            cx.subscribe(&shell, move |_, request: &CallRequest, _| {
                heard.borrow_mut().push(*request);
            })
            .detach();
        });
        let call = |muted: bool| Call {
            state: CallState {
                active: true,
                muted,
                deafened: false,
            },
            place: "Field work".into(),
            server: "RS".into(),
            route: "chat/channel/general".parse().unwrap(),
            elapsed: Duration::from_secs(3 * 60 + 5),
            push_to_talk: false,
        };
        second.change(|s, _, cx| s.show_call(Some(call(false)), cx));
        let page = crate::tests::tree(&mut first.view).to_string();
        let bar = "Return to the call in Field work, 3 minutes 5 seconds";
        assert!(page.contains(bar), "{page}");
        // The key, and the tray without any window.
        first.change(|s, w, cx| {
            s.run_command("mute", w, cx);
            assert!(!s.call_state(cx).muted, "not yet");
            s.call_command("deafen", cx);
            s.call_command("leave-call", cx);
            assert!(s.call_state(cx).active);
        });
        let all = std::mem::take(&mut *asked.borrow_mut());
        let expected = [
            CallRequest::Mute(true),
            CallRequest::Deafen(true),
            CallRequest::Leave,
        ];
        assert_eq!(all, expected);
        first.change(|s, _, cx| s.show_call(Some(call(true)), cx));
        second.change(|s, _, cx| assert!(s.call_state(cx).muted));
        // From muted it asks for the opposite.
        first.change(|s, _, cx| s.call_command("mute", cx));
        assert_eq!(*asked.borrow(), [CallRequest::Mute(false)]);
        first.change(|s, _, cx| s.show_call(None, cx));
        second.change(|s, _, cx| assert!(!s.call_state(cx).active));
    }

    #[test]
    fn space_is_for_talking_in_the_whole_window_but_not_where_someone_types() {
        let (mut first, _second) = pair();
        first.view.simulate_accessibility_activation();
        let asked = Rc::<RefCell<Vec<CallRequest>>>::default();
        let heard = asked.clone();
        let shell = first.shell.clone();
        first.view.update(|w, cx| {
            w.activate_window();
            cx.subscribe(&shell, move |_, request: &CallRequest, _| {
                heard.borrow_mut().push(*request);
            })
            .detach();
        });
        let call = |push_to_talk: bool| Call {
            state: CallState {
                active: true,
                ..CallState::default()
            },
            place: "Field work".into(),
            server: "RS".into(),
            route: "chat/channel/general".parse().unwrap(),
            elapsed: Duration::ZERO,
            push_to_talk,
        };
        let space = Keystroke::parse("space").unwrap();
        let down = |side: &mut Side| {
            side.view.simulate_event(KeyDownEvent {
                keystroke: space.clone(),
                is_held: false,
                prefer_character_input: false,
            });
        };
        let up = |side: &mut Side| {
            side.view.simulate_event(KeyUpEvent {
                keystroke: space.clone(),
            });
        };
        let take = || std::mem::take(&mut *asked.borrow_mut());
        // A button has the keyboard, and Space doesn't press it.
        let focus_mute = |s: &mut Shell, w: &mut Window, cx: &mut Context<Shell>| {
            let divider = s.divider.clone();
            w.focus(&divider, cx);
        };
        first.change(focus_mute);
        first.change(|s, _, cx| s.show_call(Some(call(false)), cx));
        down(&mut first);
        up(&mut first);
        assert_eq!(take(), [], "they don't use it");
        first.change(|s, _, cx| s.show_call(Some(call(true)), cx));
        down(&mut first);
        down(&mut first);
        assert_eq!(take(), [CallRequest::Talk(true)], "once");
        up(&mut first);
        assert_eq!(take(), [CallRequest::Talk(false)]);
        // The composer.
        first.change(|s, w, cx| {
            let composer = s.input.focus_handle(cx);
            w.focus(&composer, cx);
        });
        first.view.update(|w, cx| w.draw(cx).clear(cx));
        down(&mut first);
        up(&mut first);
        assert_eq!(take(), []);
        // Also while an input method composes, which has other keys.
        first.change(|s, _, cx| {
            s.input.update(cx, |field, cx| {
                field.marked_range = Some(0..0);
                cx.notify();
            });
        });
        first.view.update(|w, cx| w.draw(cx).clear(cx));
        down(&mut first);
        up(&mut first);
        assert_eq!(take(), []);
        // Another app gets the keyboard while the key is down.
        first.change(focus_mute);
        first.view.update(|w, cx| w.draw(cx).clear(cx));
        down(&mut first);
        first.view.deactivate_window();
        assert_eq!(take(), [CallRequest::Talk(true), CallRequest::Talk(false)]);
    }

    #[test]
    fn a_drop_in_the_middle_joins_a_pane_in_either_window() {
        let (mut first, mut second) = pair();
        // Onto its own pane, nothing happens.
        first.drag(at(110., 70.), at(500., 500.));
        assert_eq!(first.routes(CHAT), [DESIGN, BOARD, THEO, NOTES]);
        first.drag(at(110., 70.), at(1150., 500.));
        assert_eq!(first.routes(CHAT), [BOARD, THEO, NOTES]);
        assert_eq!(first.routes(DRIVE), [ROADMAP, GUIDE, DESIGN]);
        assert_eq!(first.active(), (DRIVE, DESIGN));
        first.drag(at(110., 70.), at(SECOND + 1150., 500.));
        assert_eq!(first.routes(CHAT), [THEO, NOTES]);
        assert_eq!(second.routes(DRIVE), [ROADMAP, GUIDE, BOARD]);
        assert_eq!(second.active(), (DRIVE, BOARD));
    }

    #[test]
    fn unsaved_message_edits_move_with_their_tab() {
        let (mut first, mut second) = pair();
        first.change(|s, w, cx| {
            for route in [GENERAL, DESIGN] {
                s.navigate(route, w, cx);
                let composer = s.editor(DESIGN).clone();
                composer.update(cx, |f, cx| f.restore("Sent".into(), cx));
                s.send_message(DESIGN, cx);
                let key = (0, route);
                let index = s.views.local_history[&key].messages().len() - 1;
                s.start_edit(DESIGN, key, index, w, cx);
                let fields: Vec<_> = s.edit_fields(DESIGN).cloned().collect();
                for field in fields {
                    field.update(cx, |f, cx| f.restore("Unsaved".into(), cx));
                }
            }
        });
        first.change(|s, w, cx| s.move_to_next_window(w, cx));
        second.change(|s, w, cx| {
            let tab = s.workspace.current().active();
            assert_eq!(s.edit_fields(tab).count(), 2);
            for field in s.edit_fields(tab) {
                assert_eq!(field.read(cx).content, "Unsaved");
            }
            assert_eq!(s.design_message(1000).unwrap().body, "Sent");
            s.save_edit(tab, (0, DESIGN), w, cx);
            // The conversation behind this one kept its own.
            s.navigate(GENERAL, w, cx);
            s.save_edit(tab, (0, GENERAL), w, cx);
        });
        first.change(|s, _, _| {
            assert!(s.edit_fields(DESIGN).next().is_none());
            assert_eq!(s.design_message(1000).unwrap().body, "Unsaved");
            let general = s.views.local_history[&(0, GENERAL)].messages();
            assert_eq!(general.last().unwrap().body, "Unsaved");
        });
    }

    #[test]
    fn only_current_tabs_of_the_same_server_move() {
        let (mut first, mut second) = pair();
        let drag = first.change(|s, w, cx| DragTab {
            source: cx.weak_entity(),
            window: w.window_handle(),
            server: s.server,
            tab: DESIGN,
        });
        let target = second.shell.downgrade();
        let fits = |side: &mut Side| {
            side.view
                .update(|_, cx| drag.fits(&target, Landing::Beside, cx))
        };
        assert!(fits(&mut first));

        first.change(|s, _, _| s.move_pending = true);
        assert!(!fits(&mut first));
        first.change(|s, _, cx| {
            s.move_pending = false;
            s.input.update(cx, |f, _| f.marked_range = Some(0..0));
        });
        assert!(!fits(&mut first));
        first.change(|s, _, cx| s.input.update(cx, |f, _| f.marked_range = None));
        assert!(fits(&mut first));

        second.change(|s, w, cx| s.switch_server(1, w, cx));
        assert!(!fits(&mut first));
        first.drag(at(110., 70.), at(SECOND + 110., 70.));
        assert_eq!(first.routes(CHAT), [DESIGN, BOARD, THEO, NOTES]);
        assert_eq!(second.routes(CHAT), [INBOX]);
        first.change(|s, w, cx| assert!(s.next_window(w, cx).is_none()));

        // The drag began on the server the source has since left.
        first.change(|s, w, cx| s.switch_server(1, w, cx));
        assert!(!fits(&mut first));
        for side in [&mut first, &mut second] {
            side.change(|s, w, cx| s.switch_server(0, w, cx));
        }
        assert!(fits(&mut first));

        // Live and diagnostic windows have no shared chat.
        let group = second.change(|s, _, _| s.shared_chat.take());
        assert!(!fits(&mut first));
        second.change(|s, _, _| s.shared_chat = group);
        first.change(|s, w, cx| s.command(Command::Close(DESIGN), w, cx));
        assert!(!fits(&mut first));
    }

    #[test]
    fn the_last_tab_moves_into_an_empty_window_and_back() {
        let (mut first, mut second) = pair();
        second.change(|s, w, cx| {
            while !s.detached {
                s.command(Command::Close(s.workspace.current().active()), w, cx);
            }
        });
        first.change(|s, w, cx| s.move_to_next_window(w, cx));
        assert_eq!(first.routes(CHAT), [BOARD, THEO, NOTES]);
        assert_eq!(second.active().1, DESIGN);
        second.change(|s, w, cx| {
            assert!(!s.detached);
            let tab = s.workspace.current().active();
            assert_eq!(s.views.history[&tab].0, [GENERAL]);
            s.move_to_next_window(w, cx);
        });
        assert!(second.change(|s, _, _| s.detached));
        assert_eq!(first.active(), (CHAT, DESIGN));
        assert_eq!(first.routes(CHAT).len(), 4);
        second.change(|s, w, cx| assert!(s.next_window(w, cx).is_none()));
        // The whole empty strip takes a tab, including the area past the plus.
        first.drag(at(110., 70.), at(SECOND + 430., 70.));
        assert_eq!(second.active().1, BOARD);
    }

    #[test]
    fn a_window_the_pointer_enters_right_after_the_release_takes_the_tab() {
        let (mut first, mut second) = pair();
        let asked = first.requests();
        for late in [true, false] {
            first.hold(at(110., 70.));
            // What a release outside the window does on Wayland.
            first.view.update(|_, cx| {
                let carry = cx.default_global::<Dragging>().0.take().unwrap();
                await_entry(carry.tab, cx);
            });
            first.let_go(at(110., -50.));
            if late {
                first.view.executor().advance_clock(HANDOVER);
                first.view.run_until_parked();
            }
            second.view.simulate_mouse_move(
                at(290., 70.),
                None::<MouseButton>,
                Modifiers::default(),
            );
            if late {
                assert_eq!(first.routes(CHAT), [DESIGN, BOARD, THEO, NOTES]);
                assert_eq!(second.routes(CHAT), [DESIGN, BOARD, THEO, NOTES]);
                // No window of ours was there, so it asked for its own.
                let request = asked.take().pop().unwrap();
                first.change(|s, w, cx| s.finish_move(&request, false, w, cx));
            }
        }
        assert!(asked.take().is_empty());
        assert_eq!(first.routes(CHAT), [BOARD, THEO, NOTES]);
        assert_eq!(second.routes(CHAT), [DESIGN, DESIGN, BOARD, THEO, NOTES]);
        assert_eq!(second.active(), (CHAT, DESIGN));

        // Over something that takes no tab, it stays where it was.
        first.hold(at(110., 70.));
        first.view.update(|_, cx| {
            let carry = cx.default_global::<Dragging>().0.take().unwrap();
            await_entry(carry.tab, cx);
        });
        first.let_go(at(110., -50.));
        let plain = Modifiers::default();
        let bar = at(WIDTH / 2., 5.);
        second
            .view
            .simulate_mouse_move(bar, None::<MouseButton>, plain);
        first.view.executor().advance_clock(HANDOVER * 2);
        first.view.run_until_parked();
        assert!(asked.take().is_empty());
        assert_eq!(first.routes(CHAT), [BOARD, THEO, NOTES]);
        assert_eq!(second.routes(CHAT), [DESIGN, DESIGN, BOARD, THEO, NOTES]);
    }

    /// Someone begins something in a tab while its new window opens.
    #[test]
    fn a_tab_with_new_work_stays_when_its_window_has_opened() {
        let (mut first, mut second, tab) = stubborn(None, true);
        DIRTY.set(false);
        let asked = first.requests();
        first.change(|s, _, cx| s.detach(tab, cx));
        let request = asked.take().pop().unwrap();
        second.change(|s, w, cx| {
            assert!(s.restore_layout(&request.layout, w, cx));
            assert!(s.receive_move(&request, cx));
        });
        DIRTY.set(true);
        first.change(|s, w, cx| s.finish_move(&request, true, w, cx));
        first.change(|s, _, cx| assert!(s.unsaved_in(tab, cx), "it is nowhere else"));
    }
}
