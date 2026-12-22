use super::*;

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
        if feature(route) == DESIGN {
            self.openers
                .insert(Menu::Compose(tab), cx.focus_handle().tab_stop(true));
            let filter = input::field(cx, "filter", "Find a conversation");
            filter.update(cx, |f, _| f.id = chat::view_id(tab, "filter"));
            cx.observe(&filter, |_, _, cx| cx.notify()).detach();
            self.views.filters.insert(tab, filter);
            self.views
                .toggles
                .insert(tab, cx.focus_handle().tab_stop(true));
            self.prepare_editor(tab, route, cx);
        }
        if route == ROADMAP {
            self.views.papers.insert(tab, document::Paper::new(cx));
        }
        tab
    }
    pub(super) fn target(&self, tab: Tab, cx: &App) -> FocusHandle {
        if self.detached {
            return self.open_button.clone();
        }
        match self.views.routes[&tab] {
            r if feature(r) == DESIGN && r != INBOX => self.editor(tab).focus_handle(cx),
            ROADMAP => self.views.papers[&tab].focus.clone(),
            _ => self.views.previews[&tab].clone(),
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
    fn forget_tab(&mut self, tab: Tab) {
        self.mru.retain(|x| *x != tab);
        self.views.hidden.remove(&tab);
        self.views.editors.remove(&tab);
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
        self.views.previews.remove(&tab);
        if tab.0 > 10 {
            self.views.tabs.remove(&tab);
            self.views.closes.remove(&tab);
            self.views.routes.remove(&tab);
        }
    }
    fn close_tab(&mut self, tab: Tab, w: &Window, cx: &App) -> FocusHandle {
        let owner = self.workspace.root().owner(tab).unwrap();
        let old = self.workspace.root().leaf(owner).unwrap();
        let index = old.tabs().iter().position(|x| *x == tab).unwrap();
        let active = old.active() == tab;
        let strip = self.focused_tab(w).is_some();
        if let Node::Split { ratio, .. } = self.workspace.root() {
            self.saved_ratio = *ratio;
        }
        self.views.history.remove(&tab);
        if !self.workspace.close(tab) {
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
            return self.views.tabs[&leaf.tabs()[index.min(leaf.tabs().len() - 1)]].clone();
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
        self.memory
            .get(&self.workspace.focused())
            .cloned()
            .unwrap_or_else(|| self.target(self.workspace.current().active(), cx))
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
                    self.memory.remove(&from);
                }
                self.memory.remove(&pane);
                self.workspace.move_tab(tab, pane, at);
                self.views.tabs[&tab].clone()
            }
            Command::Close(tab) => self.close_tab(tab, w, cx),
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
        self.update_conversation(w);
        w.focus(&target, cx);
        cx.notify()
    }
    pub(super) fn navigate(&mut self, route: Tab, w: &mut Window, cx: &mut Context<Self>) {
        let tab = self.workspace.current().active();
        let old = self.views.routes[&tab];
        if old != route {
            let history = self.views.history.entry(tab).or_default();
            history.0.push(old);
            history.1.clear();
            self.prepare_editor(tab, route, cx);
            self.views.routes.insert(tab, route);
        }
        self.command(Command::Activate(tab), w, cx)
    }
    pub(super) fn history(&mut self, forward: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.detached {
            return;
        }
        let tab = self.workspace.current().active();
        let (back, next) = self.views.history.entry(tab).or_default();
        let (from, to) = if forward { (next, back) } else { (back, next) };
        if let Some(route) = from.pop() {
            to.push(self.views.routes[&tab]);
            self.prepare_editor(tab, route, cx);
            self.views.routes.insert(tab, route);
            self.command(Command::Activate(tab), w, cx)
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
        let from = self.workspace.focused();
        let tab = self.allocate(route, cx);
        if self.views.hidden.contains(&origin) {
            self.views.hidden.insert(tab);
        }
        if self.detached {
            self.workspace = Workspace::new(from, tab);
            self.detached = false;
        } else if let Some(leaf) = self.workspace.root().leaf(to) {
            let at = leaf
                .tabs()
                .iter()
                .position(|x| *x == leaf.active())
                .unwrap()
                + 1;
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
    pub(super) fn switch_server(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.server == index {
            return;
        }
        self.remember(w, cx);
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
            self.server,
            Session {
                workspace: std::mem::replace(&mut self.workspace, next.workspace),
                ratio: self.saved_ratio,
                memory: std::mem::replace(&mut self.memory, next.memory),
                empty: self.detached,
            },
        );
        self.server = index;
        self.saved_ratio = next.ratio;
        self.detached = next.empty;
        self.update_conversation(w);
        self.directory_overlay = None;
        let name = SERVERS[index].1;
        w.set_window_title(&format!("Aulora · {name}"));
        self.search.update(cx, |f, cx| {
            f.reset(w, cx);
            f.placeholder = format!("Search {name}").into();
        });
        w.focus(&self.restore(cx), cx);
        cx.notify();
    }
    fn focused_tab(&self, w: &Window) -> Option<Tab> {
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

mod keys;
