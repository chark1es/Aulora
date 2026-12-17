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
        let tab = Tab(self.next_id);
        self.next_id += 1;
        self.tabs.insert(tab, cx.focus_handle().tab_stop(true));
        self.closes.insert(tab, cx.focus_handle().tab_stop(true));
        self.previews.insert(tab, cx.focus_handle().tab_stop(true));
        self.routes.insert(tab, route);
        if feature(route) == DESIGN {
            self.toggles.insert(tab, cx.focus_handle().tab_stop(true));
            self.prepare_editor(tab, route, cx);
        }
        if route == ROADMAP && tab != ROADMAP {
            self.papers
                .insert(tab, (cx.focus_handle().tab_stop(true), ScrollHandle::new()));
        }
        tab
    }
    pub(super) fn target(&self, tab: Tab, cx: &App) -> FocusHandle {
        if self.detached {
            return self.open_button.clone();
        }
        match self.routes[&tab] {
            r if feature(r) == DESIGN && r != INBOX => self.editor(tab).focus_handle(cx),
            ROADMAP => self.papers.get(&tab).map_or(&self.paper, |p| &p.0).clone(),
            _ => self.previews[&tab].clone(),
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
    fn close_tab(&mut self, tab: Tab, w: &Window, cx: &App) -> FocusHandle {
        let owner = self.workspace.root().owner(tab).unwrap();
        let old = self.workspace.root().leaf(owner).unwrap();
        let index = old.tabs().iter().position(|x| *x == tab).unwrap();
        let active = old.active() == tab;
        let strip = self.focused_tab(w).is_some();
        if let Node::Split { ratio, .. } = self.workspace.root() {
            self.saved_ratio = *ratio;
        }
        if !self.workspace.close(tab) {
            self.detached = true;
            return self.open_button.clone();
        }
        self.mru.retain(|x| *x != tab);
        self.history.remove(&tab);
        self.hidden.remove(&tab);
        self.editors.remove(&tab);
        self.toggles.remove(&tab);
        self.papers.remove(&tab);
        self.previews.remove(&tab);
        if tab.0 > 10 {
            self.tabs.remove(&tab);
            self.closes.remove(&tab);
            self.routes.remove(&tab);
        }
        self.memory.remove(&owner);
        let leaf = self.workspace.current();
        if leaf.id != owner {
            return self.restore(cx);
        }
        if !active {
            return self.tabs[&leaf.tabs()[index.min(leaf.tabs().len() - 1)]].clone();
        }
        if let Some(&last) = self.mru.iter().find(|x| leaf.tabs().contains(x)) {
            self.workspace.activate(owner, last);
        }
        let next = self.workspace.current().active();
        if strip {
            self.tabs[&next].clone()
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
                self.tabs[&tab].clone()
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
                    self.tabs[&tab].clone()
                }
            }
        };
        w.focus(&target, cx);
        cx.notify()
    }
    pub(super) fn navigate(&mut self, route: Tab, w: &mut Window, cx: &mut Context<Self>) {
        let tab = self.workspace.current().active();
        let old = self.routes[&tab];
        if old != route {
            let history = self.history.entry(tab).or_default();
            history.0.push(old);
            history.1.clear();
            self.prepare_editor(tab, route, cx);
            self.routes.insert(tab, route);
        }
        self.command(Command::Activate(tab), w, cx)
    }
    pub(super) fn history(&mut self, forward: bool, w: &mut Window, cx: &mut Context<Self>) {
        let tab = self.workspace.current().active();
        let (back, next) = self.history.entry(tab).or_default();
        let (from, to) = if forward { (next, back) } else { (back, next) };
        if let Some(route) = from.pop() {
            to.push(self.routes[&tab]);
            self.prepare_editor(tab, route, cx);
            self.routes.insert(tab, route);
            self.command(Command::Activate(tab), w, cx)
        }
    }
    fn matching(&self, p: Pane, route: Tab, rail: bool) -> Option<Tab> {
        let leaf = self.workspace.root().leaf(p)?;
        let matches = |t: &Tab| {
            if rail {
                feature(self.routes[t]) == feature(route)
            } else {
                self.routes[t] == route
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
                && feature(self.routes[&origin]) == feature(route)
                && feature(route) == DESIGN
            {
                return self.navigate(route, w, cx);
            }
        }
        let tab = self.allocate(route, cx);
        if self.hidden.contains(&origin) {
            self.hidden.insert(tab);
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
            self.routes[&self.workspace.current().active()],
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
        self.directory_overlay = None;
        let name = SERVERS[index].1;
        w.set_window_title(&format!("Aulora · {name}"));
        for (field, title) in [
            (&self.search, format!("Search {name}")),
            (&self.filter, "Find a conversation".into()),
        ] {
            field.update(cx, |f, cx| {
                f.reset(w, cx);
                f.placeholder = title.into();
            });
        }
        w.focus(&self.restore(cx), cx);
        cx.notify();
    }
    fn focused_tab(&self, w: &Window) -> Option<Tab> {
        self.workspace
            .current()
            .tabs()
            .iter()
            .copied()
            .find(|t| self.tabs[t].is_focused(w) || self.closes[t].is_focused(w))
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

impl Shell {
    pub(super) fn call_key(&mut self, mute: bool, cx: &mut Context<Self>) {
        self.announcement = if mute {
            self.muted = !self.muted;
            if self.muted {
                "Microphone muted"
            } else {
                "Microphone on"
            }
        } else {
            self.deafened = !self.deafened;
            if self.deafened {
                "Deafened"
            } else {
                "Sound on"
            }
        };
        let message = self.announcement;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(3))
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.announcement == message {
                    this.announcement = "";
                    cx.notify()
                }
            });
        })
        .detach();
        cx.notify()
    }
    fn digit(&mut self, n: usize, m: Modifiers, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let mac = cfg!(target_os = "macos");
        if exact(m, !mac, mac, false, mac) && n < 7 {
            self.visit(FEATURES[n], true, false, false, w, cx)
        } else if exact(m, true, false, !mac, mac) && n < 4 {
            self.switch_server(n, w, cx)
        } else if exact(m, false, !mac, false, mac) && !self.detached {
            let l = self.workspace.current();
            let count = self.capacity(l, self.pane_width(l.id, w));
            let index = if n == 8 {
                l.tabs().len() - 1
            } else if n < count {
                navigation::tabs::visible_index(l, count, n)
            } else {
                return true;
            };
            self.command(Command::SelectTab(l.tabs()[index]), w, cx)
        } else {
            return false;
        }
        true
    }
    fn global(&mut self, key: &str, m: Modifiers, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let plain = m == Modifiers::default();
        if self.call && modified(m, true) && matches!(key, "m" | "d") {
            self.call_key(key == "m", cx);
            return true;
        }
        if (key == "k" && modified(m, m.shift)) || (key == "t" && modified(m, false)) {
            self.palette(key == "t", w, cx);
            return true;
        }
        if (key == "f" && modified(m, true)) || (cfg!(windows) && key == "e" && modified(m, false))
        {
            self.dismiss(w, cx);
            w.focus(&self.search.focus_handle(cx), cx);
            return true;
        }
        if self.popup.is_some()
            && self.menu().is_none()
            && !m.control
            && !m.platform
            && !m.alt
            && (key.len() == 1 || key == "space")
        {
            return false;
        }
        if self.popup.is_some() && self.popup_key(key, m, w, cx) {
            return true;
        }
        if plain
            && matches!(key, "up" | "down")
            && let Some((&menu, _)) = self.openers.iter().find(|(_, h)| h.is_focused(w))
        {
            self.open_menu(menu, Some(key == "up"), w, cx);
            return true;
        }
        if let Ok(n @ 1..=9) = key.parse() {
            return self.digit(n - 1, m, w, cx);
        }
        self.workspace_key(key, m, w, cx)
    }
    fn workspace_key(
        &mut self,
        key: &str,
        m: Modifiers,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mac = cfg!(target_os = "macos");
        let plain = m == Modifiers::default();
        match key {
            "tab" if exact(m, true, false, m.shift, false) => self.cycle(m.shift, w, cx),
            "pageup" | "pagedown" if !mac && modified(m, false) => {
                self.cycle(key == "pageup", w, cx)
            }
            "[" | "]" if mac && modified(m, true) => self.cycle(key == "[", w, cx),
            "[" | "]" if mac && modified(m, false) => self.history(key == "]", w, cx),
            "left" | "right" if !mac && exact(m, false, true, false, false) => {
                self.history(key == "right", w, cx)
            }
            "left" | "right" if mac && exact(m, false, true, false, true) => self.command(
                Command::Focus(self.columns(self.width(w)).adjacent(
                    self.workspace.focused(),
                    key == "left",
                    false,
                )),
                w,
                cx,
            ),
            "f6" if plain
                || m == Modifiers::shift()
                || mac && m.function && !m.control && !m.alt && !m.platform =>
            {
                self.command(
                    Command::Focus(self.columns(self.width(w)).adjacent(
                        self.workspace.focused(),
                        m.shift,
                        true,
                    )),
                    w,
                    cx,
                );
                self.record("f6", Point::default(), w, cx)
            }
            "w" if modified(m, false) && !self.detached => {
                let t = self
                    .focused_tab(w)
                    .unwrap_or(self.workspace.current().active());
                self.command(Command::Close(t), w, cx);
                self.record("ctrl-w", Point::default(), w, cx)
            }
            "\\" if modified(m, false) => self.show_other(self.workspace.focused(), w, cx),
            "tab" if m == Modifiers::shift() => w.focus_prev(cx),
            "tab" if plain => w.focus_next(cx),
            _ => return false,
        }
        true
    }
    pub(super) fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let m = e.keystroke.modifiers;
        let key = e.keystroke.key.as_str();
        if (cfg!(windows) && m.control && m.alt)
            || [
                self.editor(self.workspace.current().active()),
                &self.query,
                &self.filter,
                &self.search,
            ]
            .into_iter()
            .any(|f| f.focus_handle(cx).is_focused(w) && f.read(cx).marked_range.is_some())
        {
            return;
        }
        if self.global(key, m, w, cx) {
            cx.stop_propagation();
            return;
        }
        if m != Modifiers::default() {
            return;
        }
        match key {
            "escape" if self.directory_overlay.take().is_some() => {
                w.focus(&self.toggles[&self.workspace.current().active()], cx);
                cx.notify()
            }
            "up" | "down" | "pageup" | "pagedown" if self.paper.is_focused(w) => {
                self.scroll_document(key, cx)
            }
            _ if self.split_key(key, w, cx) => {}
            _ if self.diagnostic(key, w, cx) => {}
            _ => return,
        }
        cx.stop_propagation()
    }
}
