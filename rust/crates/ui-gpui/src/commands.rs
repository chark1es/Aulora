use super::*;

/// Keep navigation state only. Editors and messages belong to the conversation,
/// so a reopened tab picks up any changes made in another pane.
pub(super) struct ClosedTab {
    route: Tab,
    pane: Option<Pane>,
    index: usize,
    hidden: bool,
    history: Option<(Vec<Tab>, Vec<Tab>)>,
    scroll: Option<transfer::Scroll>,
}

pub(super) fn other(p: Pane) -> Pane {
    if p == CHAT { DRIVE } else { CHAT }
}
pub(super) fn primary(m: Modifiers) -> bool {
    if cfg!(target_os = "macos") {
        m.platform
    } else {
        m.control
    }
}
pub(super) fn exact(m: Modifiers, ctrl: bool, alt: bool, shift: bool, cmd: bool) -> bool {
    m.control == ctrl && m.alt == alt && m.shift == shift && m.platform == cmd && !m.function
}
pub(super) fn modified(m: Modifiers, shift: bool) -> bool {
    let mac = cfg!(target_os = "macos");
    exact(m, !mac, false, shift, mac)
}
impl Shell {
    pub(super) fn allocate(&mut self, route: Tab, cx: &mut Context<Self>) -> Tab {
        let route = if self.server_info(cx).live {
            features::current(route)
        } else {
            route
        };
        let tab = Tab(self.views.next_id);
        self.views.next_id += 1;
        self.views
            .tabs
            .insert(tab, cx.focus_handle().tab_stop(true));
        self.views
            .closes
            .insert(tab, cx.focus_handle().tab_stop(true));
        self.views
            .previews
            .insert(tab, cx.focus_handle().tab_stop(true));
        self.views.routes.insert(tab, route);
        if let Some(screen) = self.open_screen(route, tab, cx) {
            self.views.screens.insert(tab, screen);
            return tab;
        }
        if feature(route) == DESIGN {
            self.openers.insert(Menu::Compose(tab), Opener::new(cx));
            let filter = input::field(cx, "filter", "Filter conversations");
            filter.update(cx, |f, _| f.id = chat::view_id(tab, "filter"));
            cx.observe(&filter, |_, _, cx| cx.notify()).detach();
            self.views.filters.insert(tab, filter);
            self.views
                .toggles
                .insert(tab, cx.focus_handle().tab_stop(true));
            self.prepare_editor(tab, route, cx);
        }
        match route {
            ROADMAP => {
                self.views.papers.insert(tab, document::Paper::new(cx));
            }
            BOARD => {
                self.views.boards.insert(tab, board::View::new(tab, cx));
            }
            NOTES => {
                self.views.notes.insert(tab, notes::View::new(tab, cx));
            }
            CALENDAR | MEETINGS => {
                self.views
                    .schedules
                    .insert(tab, schedule::View::new(tab, cx));
            }
            _ => {}
        }
        tab
    }
    pub(super) fn target(&self, tab: Tab, cx: &App) -> FocusHandle {
        if let Some(page) = self.stands_in(cx) {
            return page.focus.clone();
        }
        if self.detached {
            return self.open_button.clone();
        }
        if let Some(screen) = self.views.screens.get(&tab) {
            return screen.focus_handle(cx);
        }
        match self.views.routes[&tab] {
            r if feature(r) == DESIGN && r != INBOX => self.editor(tab).focus_handle(cx),
            ROADMAP => self.views.papers[&tab].focus.clone(),
            _ => self.views.previews[&tab].clone(),
        }
    }
    /// What had the keyboard isn't there any more, such as a button that was pressed and has
    /// gone with its page. Without this no key would do anything until someone clicks.
    pub(super) fn focus_lost(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        // A question takes it back by itself.
        if w.has_active_prompt() {
            return;
        }
        let around = w.focus_lost_restore_target(cx);
        let own = || {
            let is_free = !self.has_cover() && self.popup.is_none();
            is_free.then(|| self.target(self.workspace.current().active(), cx))
        };
        if let Some(to) = around.or_else(own) {
            w.focus(&to, cx);
        }
    }
    pub(super) fn remember(&mut self, w: &Window, cx: &App) {
        let p = self.workspace.focused();
        if self.panes[&p].contains_focused(w, cx)
            && let Some(h) = w.focused(cx)
        {
            self.memory.insert(p, h);
        }
    }
    pub(super) fn forget_tab(&mut self, tab: Tab) {
        self.mru.retain(|x| *x != tab);
        self.views.hidden.remove(&tab);
        self.views.finds.remove(&tab);
        self.views.editors.remove(&tab);
        self.views.edits.retain(|(owner, _), _| *owner != tab);
        self.openers.remove(&Menu::Compose(tab));
        self.views.filters.remove(&tab);
        self.views.collapsed.retain(|(id, _)| *id != tab);
        if tab != DESIGN {
            self.views.timelines.remove(&tab);
        }
        self.views.toggles.remove(&tab);
        if tab != ROADMAP {
            self.views.papers.remove(&tab);
        }
        self.views.boards.remove(&tab);
        self.views.notes.remove(&tab);
        self.views.schedules.remove(&tab);
        self.views.previews.remove(&tab);
        self.views.reviews.remove(&tab);
        self.views.screens.remove(&tab);
        self.views.titles.remove(&tab);
        self.views.mounts.remove(&tab);
        if tab.0 > 10 {
            self.views.tabs.remove(&tab);
            self.views.closes.remove(&tab);
            self.views.routes.remove(&tab);
        }
    }
    fn close_tab(&mut self, tab: Tab, remember: bool, w: &Window, cx: &App) -> FocusHandle {
        let owner = self.workspace.root().owner(tab).unwrap();
        let old = self.workspace.root().leaf(owner).unwrap();
        let index = old.tabs().iter().position(|x| *x == tab).unwrap();
        let active = old.active() == tab;
        let strip = self.focused_tab(w).is_some();
        if let Node::Split { ratio, .. } = self.workspace.root() {
            self.saved_ratio = *ratio;
        }
        if remember {
            let scroll = if self.live.is_none() {
                self.scroll_of(tab, cx)
            } else {
                None
            };
            let closed = &mut self.views.closed[self.server];
            if closed.len() == 10 {
                closed.remove(0);
            }
            closed.push(ClosedTab {
                route: self.views.routes[&tab],
                pane: Some(owner),
                index,
                hidden: self.views.hidden.contains(&tab),
                history: self.views.history.remove(&tab),
                scroll,
            });
        } else {
            self.views.history.remove(&tab);
        }
        if !self.workspace.close(tab) {
            self.views.finds.remove(&tab);
            // It is only the place of an empty window now. An answer that its
            // screen still waits for has nothing to change here.
            self.views.mounts.remove(&tab);
            self.detached = true;
            return self.open_button.clone();
        }
        self.forget_tab(tab);
        self.memory.remove(&owner);
        let leaf = self.workspace.current();
        if leaf.id != owner {
            return self.restore(cx);
        }
        if !active {
            // Stay in the same visible slot, or the one to its left when
            // the wider neighbour still doesn't fit after the close.
            let visible = self.capacity(leaf, self.pane_width(owner, w));
            let next = navigation::tabs::visible_index(leaf, visible, index.min(visible - 1));
            return self.views.tabs[&leaf.tabs()[next]].clone();
        }
        if let Some(&last) = self.mru.iter().find(|x| leaf.tabs().contains(x)) {
            self.workspace.activate(owner, last);
        }
        let next = self.workspace.current().active();
        if strip {
            self.views.tabs[&next].clone()
        } else {
            self.target(next, cx)
        }
    }
    fn restore(&self, cx: &App) -> FocusHandle {
        if let Some(page) = self.stands_in(cx) {
            return page.focus.clone();
        }
        self.memory
            .get(&self.workspace.focused())
            .cloned()
            .unwrap_or_else(|| self.target(self.workspace.current().active(), cx))
    }
    pub(super) fn reopen_tab(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(closed) = self.views.closed[self.server].pop() else {
            return;
        };
        let tab = self.allocate(closed.route, cx);
        if closed.hidden {
            self.views.hidden.insert(tab);
        }
        if let Some(history) = closed.history {
            self.views.history.insert(tab, history);
        }
        if let Some(scroll) = closed.scroll {
            self.scroll_like(tab, scroll, cx);
        }
        let pane = closed.pane.unwrap_or_else(|| self.workspace.focused());
        self.place_tab(tab, pane, closed.index, w, cx);
    }
    pub(super) fn command(&mut self, cmd: Command, w: &mut Window, cx: &mut Context<Self>) {
        self.directory_overlay = None;
        let target = match cmd {
            Command::Focus(id) => {
                if id == self.workspace.focused() || self.workspace.root().leaf(id).is_none() {
                    return;
                }
                self.remember(w, cx);
                self.workspace.focus(id);
                self.restore(cx)
            }
            Command::Move(tab, pane, at) => {
                if let Some(from) = self.workspace.root().owner(tab) {
                    if from != pane {
                        self.remember_divider(tab);
                    }
                    self.memory.remove(&from);
                }
                self.memory.remove(&pane);
                self.workspace.move_tab(tab, pane, at);
                self.views.tabs[&tab].clone()
            }
            Command::Close(tab) => {
                if !self.may_leave(Leaving::Close(tab), w, cx) {
                    return;
                }
                self.close_tab(tab, true, w, cx)
            }
            Command::Discard(tab) => self.close_tab(tab, true, w, cx),
            Command::MovedOut(tab) => self.close_tab(tab, false, w, cx),
            Command::Activate(tab) | Command::SelectTab(tab) => {
                let p = self
                    .workspace
                    .root()
                    .owner(tab)
                    .unwrap_or(self.workspace.focused());
                self.workspace.activate(p, tab);
                self.memory.remove(&p);
                self.mru.retain(|t| *t != tab);
                self.mru.insert(0, tab);
                if matches!(cmd, Command::Activate(_)) {
                    self.target(tab, cx)
                } else {
                    self.views.tabs[&tab].clone()
                }
            }
        };
        // A later split can reuse a collapsed pane's slot. Forget it as
        // soon as the pane disappears, including after a drag between panes.
        for tab in &mut self.views.closed[self.server] {
            tab.pane = tab
                .pane
                .filter(|p| self.workspace.root().leaf(*p).is_some());
        }
        self.update_conversation(w);
        w.focus(&target, cx);
        cx.notify()
    }
    pub(super) fn navigate(&mut self, route: Tab, w: &mut Window, cx: &mut Context<Self>) {
        let tab = self.workspace.current().active();
        let old = self.views.routes[&tab];
        if old != route {
            if self.screen_unsaved(tab, cx) {
                // Nothing to ask, as the destination can have its own tab.
                return self.open_route(route, self.workspace.focused(), w, cx);
            }
            let history = self.views.history.entry(tab).or_default();
            history.0.push(old);
            history.1.clear();
            self.views.finds.remove(&tab);
            self.set_route(tab, route, cx);
        }
        self.command(Command::Activate(tab), w, cx)
    }
    pub(super) fn history(&mut self, forward: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.detached {
            return;
        }
        let tab = self.workspace.current().active();
        let (back, next) = self.views.history.entry(tab).or_default();
        let empty = if forward { next } else { back }.is_empty();
        if !empty && self.may_leave(Leaving::Go(tab, forward), w, cx) {
            self.go(tab, forward, w, cx);
        }
    }
    fn go(&mut self, tab: Tab, forward: bool, w: &mut Window, cx: &mut Context<Self>) {
        let (back, next) = self.views.history.entry(tab).or_default();
        let (from, to) = if forward { (next, back) } else { (back, next) };
        if let Some(route) = from.pop() {
            to.push(self.views.routes[&tab]);
            self.views.finds.remove(&tab);
            self.set_route(tab, route, cx);
            self.command(Command::Activate(tab), w, cx)
        }
    }
    /// Shows another destination of the same feature in a tab.
    fn set_route(&mut self, tab: Tab, route: Tab, cx: &mut Context<Self>) {
        self.views.routes.insert(tab, route);
        self.views.titles.remove(&tab);
        match self.open_screen(route, tab, cx) {
            Some(screen) => {
                self.views.screens.insert(tab, screen);
            }
            None => {
                self.views.screens.remove(&tab);
                self.prepare_editor(tab, route, cx);
            }
        }
    }
    fn matching(&self, p: Pane, route: Tab, rail: bool) -> Option<Tab> {
        let leaf = self.workspace.root().leaf(p)?;
        let matches = |t: &Tab| {
            if rail {
                feature(self.views.routes[t]) == feature(route)
            } else {
                self.views.routes[t] == route
            }
        };
        std::iter::once(leaf.active())
            .chain(self.mru.iter().copied())
            .chain(leaf.tabs().iter().copied())
            .find(|t| leaf.tabs().contains(t) && matches(t))
    }
    pub(super) fn visit(
        &mut self,
        route: Tab,
        rail: bool,
        new: bool,
        across: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let route = features::current(route);
        let from = self.workspace.focused();
        let origin = self.workspace.current().active();
        let columns = self.columns(self.width(w));
        let to = if across && !self.detached {
            if columns.count == 1 {
                other(from)
            } else {
                columns.adjacent(from, false, true)
            }
        } else {
            from
        };
        if !new && !self.detached {
            let found = self.matching(to, route, rail).or_else(|| {
                if across {
                    None
                } else {
                    columns
                        .iter()
                        .find_map(|(p, _)| self.matching(p, route, rail))
                }
            });
            if let Some(tab) = found {
                return self.command(Command::Activate(tab), w, cx);
            }
            if !rail
                && !across
                && feature(self.views.routes[&origin]) == feature(route)
                && feature(route) == DESIGN
            {
                return self.navigate(route, w, cx);
            }
        }
        self.open_route(route, to, w, cx)
    }
    fn open_route(&mut self, route: Tab, to: Pane, w: &mut Window, cx: &mut Context<Self>) {
        let origin = self.workspace.current().active();
        let tab = self.allocate(route, cx);
        if self.views.hidden.contains(&origin) {
            self.views.hidden.insert(tab);
        }
        let at = self.workspace.root().leaf(to).map_or(0, |leaf| {
            leaf.tabs()
                .iter()
                .position(|x| *x == leaf.active())
                .unwrap()
                + 1
        });
        self.place_tab(tab, to, at, w, cx);
    }
    fn place_tab(&mut self, tab: Tab, to: Pane, at: usize, w: &mut Window, cx: &mut Context<Self>) {
        let from = self.workspace.focused();
        if self.detached {
            // The empty pane retained its last tab only as a layout placeholder.
            self.forget_tab(self.workspace.current().active());
            self.workspace = Workspace::new(from, tab);
            self.detached = false;
        } else if self.workspace.root().leaf(to).is_some() {
            self.workspace.activate(to, tab);
            self.workspace.move_tab(tab, to, at);
        } else {
            self.workspace
                .split_leaf(from, to, tab, Axis::Horizontal, self.saved_ratio, false);
        }
        self.command(Command::Activate(tab), w, cx)
    }
    pub(super) fn show_other(&mut self, p: Pane, w: &mut Window, cx: &mut Context<Self>) {
        if self.detached {
            return;
        }
        self.workspace.focus(p);
        self.visit(
            self.views.routes[&self.workspace.current().active()],
            false,
            false,
            true,
            w,
            cx,
        )
    }
    /// `index` is the server's slot. See [`profile::Profile`].
    pub(super) fn switch_server(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        // A menu can still offer one that has just gone.
        if self.server == index || self.profile.read(cx).at(index).is_none() {
            return;
        }
        self.remember(w, cx);
        self.show_server(index, cx);
        self.update_conversation(w);
        self.focus_server(w, cx)
    }
    /// The part that needs no window.
    pub(super) fn show_server(&mut self, index: usize, cx: &mut Context<Self>) {
        self.open_waiting(index, cx);
        // First, because a new tab belongs to the server that is shown.
        let from = std::mem::replace(&mut self.server, index);
        let next = self.sessions.remove(&index).unwrap_or_else(|| {
            let inbox = self.allocate(INBOX, cx);
            Session {
                workspace: Workspace::new(CHAT, inbox),
                ratio: INITIAL_RATIO,
                memory: HashMap::new(),
                empty: false,
            }
        });
        self.sessions.insert(
            from,
            Session {
                workspace: std::mem::replace(&mut self.workspace, next.workspace),
                ratio: self.saved_ratio,
                memory: std::mem::replace(&mut self.memory, next.memory),
                empty: self.detached,
            },
        );
        self.lookup = lookup::Search::default();
        self.saved_ratio = next.ratio;
        self.detached = next.empty;
        self.directory_overlay = None;
    }
    pub(super) fn focus_server(&self, w: &mut Window, cx: &mut Context<Self>) {
        self.name_server(w, cx);
        w.focus(&self.restore(cx), cx);
    }
    /// The window and its search have the server's name, and the keyboard stays where it is.
    pub(super) fn name_server(&self, w: &mut Window, cx: &mut Context<Self>) {
        let name = self.server_info(cx).name.clone();
        w.set_window_title(&format!("Aulora · {name}"));
        self.search.update(cx, |f, cx| {
            f.reset(w, cx);
            f.placeholder = format!("Search {name}").into();
        });
        cx.notify();
    }
    pub(super) fn focused_tab(&self, w: &Window) -> Option<Tab> {
        self.workspace
            .current()
            .tabs()
            .iter()
            .copied()
            .find(|t| self.views.tabs[t].is_focused(w) || self.views.closes[t].is_focused(w))
    }
    pub(super) fn cycle(&mut self, previous: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.detached {
            return;
        }
        let leaf = self.workspace.current();
        let tab = self.focused_tab(w).unwrap_or(leaf.active());
        let tabs = leaf.tabs();
        let i = tabs.iter().position(|x| *x == tab).unwrap();
        let step = if previous { tabs.len() - 1 } else { 1 };
        self.command(Command::SelectTab(tabs[(i + step) % tabs.len()]), w, cx);
    }
}

pub(super) mod keys;
mod leave;
pub use keys::{CloseRequested, QuitRequested};
use leave::Leaving;
pub use leave::{Which, Work};
