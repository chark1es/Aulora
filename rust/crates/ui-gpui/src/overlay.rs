use super::*;
use commands::{modified, primary};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

/// A menu button: the focus its menu returns to, and where it last painted,
/// so that a press on it is left to its click.
pub(super) struct Opener {
    pub focus: FocusHandle,
    /// The box inside the border, which places the menu.
    pub at: Rc<Cell<Bounds<Pixels>>>,
    /// What of the whole button the last paint left unclipped.
    pub shown: Rc<Cell<Bounds<Pixels>>>,
}
impl Opener {
    /// The whole button: the recorded box sits inside its 1px border.
    pub fn outer(&self) -> Bounds<Pixels> {
        self.at.get().dilate(px(1.))
    }
    pub fn new(cx: &App) -> Self {
        Self {
            focus: cx.focus_handle().tab_stop(true),
            at: Default::default(),
            shown: Default::default(),
        }
    }
}
/// Records where an opener paints and how much of it shows. A menu placed
/// from that follows a moved button in the next frame.
fn record_bounds(opener: &Opener, open: bool) -> impl IntoElement {
    let (at, shown) = (opener.at.clone(), opener.shown.clone());
    let record = move |bounds: Bounds<Pixels>, _: &mut Window, _: &mut App| bounds;
    canvas(record, move |_, bounds, w, _| {
        shown.set(bounds.dilate(px(1.)).intersect(&w.content_mask().bounds));
        if at.replace(bounds) != bounds && open {
            w.request_animation_frame();
        }
    })
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}
/// Whether a menu item ignores a click or Enter with these modifiers: Alt
/// and the modifier that is not this platform's primary one.
fn item_ignores(m: Modifiers) -> bool {
    let mac = cfg!(target_os = "macos");
    m.alt || (m.control && mac) || (m.platform && !mac)
}
/// Makes `button` open and close `menu` (I-4). Both read the menu when the
/// press or click happens, not when the button was drawn.
pub(super) fn menu_button(
    button: Control,
    menu: Menu,
    opener: &Opener,
    expanded: bool,
    shell: WeakEntity<Shell>,
) -> Control {
    let pressed = shell.clone();
    button
        .track_focus(&opener.focus)
        .aria_expanded(expanded)
        .a11y_synthetic_children(|b| {
            let n = b.parent_node();
            n.set_has_popup(accesskit::HasPopup::Menu);
            #[cfg(test)]
            mirror_id(n);
        })
        .child(record_bounds(opener, expanded))
        // While its menu is open, a press neither takes focus from the menu
        // nor reaches the composer behind, so a drag off changes nothing.
        .on_any_mouse_down(move |_, _, cx| {
            if pressed.read_with(cx, |s, _| s.menu()).ok() == Some(Some(menu)) {
                cx.stop_propagation()
            }
        })
        .on_click(move |_, w, cx| {
            let _ = shell.update(cx, |shell, cx| shell.toggle_menu(menu, w, cx));
        })
}
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Menu {
    Servers,
    Account,
    Tabs(Pane),
    Compose(Tab),
    /// Right click or the menu key on a tab.
    Tab(Tab),
    /// The same in the text field that has focus.
    Field,
    /// A live Design row's "More actions", by view and message.
    Message(Tab, usize),
}
#[derive(Clone, Copy)]
enum Action {
    Server(usize),
    Tab(Tab, Option<&'static str>),
    Route(Tab),
    Cycle(bool),
    Reopen,
    MoveOut,
    MoveNext,
    /// Splits the tab's pane, to the left if true.
    Split(Tab, bool),
    ToPane(Tab, bool),
    /// What a tab strip has no room for.
    NewTab,
    ShowOther(Pane),
    Quit,
    Search,
    Jump,
    Setting,
    CopyLink(Tab),
    Close(Tab),
    Edit(context::Edit),
    UseTheme(Theme),
    Unread,
    /// Only the app can do it.
    Ask(AccountRequest),
    Fixture,
}
#[derive(Clone)]
struct Item {
    label: SharedString,
    action: Action,
}
impl Item {
    fn new(label: impl Into<SharedString>, action: Action) -> Self {
        Self {
            label: label.into(),
            action,
        }
    }
    fn group(&self) -> &'static str {
        match self.action {
            Action::Server(_) => "Servers",
            Action::Route(GITHUB) => "GitHub",
            Action::Route(ROADMAP | NOTES | BOARD) => "Documents",
            Action::Route(GENERAL | Tab(16)) => "Recent",
            Action::Route(DESIGN) if &*self.label == "design-review" => "Recent",
            Action::Route(route) if features::family(route).is_some() => "Open",
            Action::Route(_) => "For you",
            _ => "Commands",
        }
    }
    /// Whatever the registry has now, so a label never lies about its key.
    fn shortcut(&self, cx: &App) -> SharedString {
        let id = match self.action {
            Action::Cycle(true) => "previous-tab",
            Action::Cycle(false) => "next-tab",
            Action::MoveOut => "move-tab",
            Action::Reopen => "reopen-tab",
            Action::Search => "search",
            Action::Quit => "quit",
            Action::Split(_, true) => "split-left",
            Action::Split(_, false) => "split-right",
            Action::ToPane(_, true) => "pane-left",
            Action::ToPane(_, false) => "pane-right",
            _ => return SharedString::default(),
        };
        settings::shortcut(id, cx)
    }
}
pub(super) struct Popup {
    menu: Option<Menu>,
    new: bool,
    origin: FocusHandle,
    pub index: usize,
    handles: Vec<FocusHandle>,
    items: Vec<Item>,
    scroll: Option<ScrollHandle>,
    prefix: String,
    last: Instant,
}
impl Popup {
    pub(super) fn reset_results(&mut self) {
        if self.menu.is_none() {
            self.index = 0;
            if let Some(scroll) = &self.scroll {
                scroll.scroll_to_item(0);
            }
        }
    }

    fn type_ahead(&mut self, key: &str, prefix: bool, items: &[Item]) {
        let n = items.len();
        if !prefix || self.prefix == key {
            self.prefix.clear()
        }
        self.prefix.push_str(if key == "space" { " " } else { key });
        self.last = Instant::now();
        if let Some(i) = (1..=n)
            .map(|offset| (self.index + offset) % n)
            .find(|i| items[*i].label.to_lowercase().starts_with(&self.prefix))
        {
            self.index = i
        }
    }
}
fn dismiss_key(key: &str, m: Modifiers) -> bool {
    matches!(key, "f6" | "tab")
        || (m != Modifiers::default()
            && !matches!(
                key,
                "escape" | "enter" | "space" | "up" | "down" | "home" | "end"
            ))
}
fn menu_name(menu: Menu) -> &'static str {
    match menu {
        Menu::Servers => "Servers",
        Menu::Account => "Account",
        Menu::Tabs(_) => "All tabs",
        Menu::Compose(_) => "Add to message",
        Menu::Message(..) => "Message actions",
        Menu::Tab(_) => "Tab actions",
        Menu::Field => "Edit text",
    }
}
impl Shell {
    pub(super) fn menu(&self) -> Option<Menu> {
        self.popup.as_ref()?.menu
    }
    /// The button a menu opens from and returns focus to.
    pub(super) fn opener_of(&self, menu: Menu) -> Option<&Opener> {
        match menu {
            Menu::Message(tab, id) => self.message_row_of(tab, id).map(|row| &row.more),
            Menu::Tab(_) | Menu::Field => Some(&self.context),
            _ => self.openers.get(&menu),
        }
    }
    /// The menu whose button has focus.
    pub(super) fn focused_opener(&self, w: &Window) -> Option<Menu> {
        let opener = self.openers.iter().find(|(_, o)| o.focus.is_focused(w));
        opener
            .map(|(&menu, _)| menu)
            .or_else(|| self.focused_message_menu(w))
    }
    /// Whether a press lands on the button of `menu`, so is not outside it.
    fn on_opener(&self, menu: Menu, at: Point<Pixels>, w: &Window) -> bool {
        self.opener_of(menu).is_some_and(|o| {
            let shown = o.shown.get();
            o.focus.is_rendered(w) && !shown.is_empty() && shown.contains(&at)
        })
    }
    pub(super) fn opener(&self, button: Control, menu: Menu, cx: &Context<Self>) -> Control {
        let expanded = self.menu() == Some(menu);
        let opener = &self.openers[&menu];
        menu_button(button, menu, opener, expanded, cx.weak_entity())
    }
    fn toggle_menu(&mut self, menu: Menu, w: &mut Window, cx: &mut Context<Self>) {
        if self.menu() == Some(menu) {
            self.dismiss(w, cx)
        } else {
            self.open_menu(menu, None, w, cx)
        }
    }
    fn account_items(&self, cx: &App) -> Vec<Item> {
        use self::Action::*;
        // The settings are a tab, too.
        let has_tabs = self.stands_in(cx).is_none();
        [
            "Set a status message",
            "Online",
            "Away",
            "Do not disturb",
            "Invisible",
            "Microphone",
            "Speaker",
        ]
        .map(|n| Item::new(n, Fixture))
        .into_iter()
        .chain(Self::theme_items())
        .chain([
            Item::new("Show server list", Setting),
            Item::new("Settings", Self::feature_action("settings")),
        ])
        .chain(self.own_items(cx))
        .filter(|item| has_tabs || !matches!(item.action, Action::Route(_)))
        .collect()
    }
    /// What someone can do with the account that they have on the server shown.
    fn own_items(&self, cx: &App) -> Vec<Item> {
        if !self.server_info(cx).live {
            return vec![Item::new("Sign out", Action::Fixture)];
        }
        let mut items = vec![];
        if let action @ Action::Route(_) = Self::feature_action("account") {
            items.push(Item::new("Account and devices", action));
        }
        if self.server_info(cx).account.is_some() {
            items.push(Item::new("Sign out", Action::Ask(AccountRequest::SignOut)));
        }
        items
    }
    /// Opens a registered feature's home, if this build has it.
    fn feature_action(id: &str) -> Action {
        let home = aulora_workspace::Route::home(id).ok();
        home.and_then(|home| features::resolve(&home))
            .map_or(Action::Fixture, Action::Route)
    }
    fn theme_items() -> [Item; 3] {
        theme::CHOICES.map(|(label, theme)| Item::new(label, Action::UseTheme(theme)))
    }
    /// Where else in this window the tab can go now.
    fn pane_items(&self, tab: Tab) -> Vec<Item> {
        let root = self.workspace.root();
        let splits = root
            .owner(tab)
            .is_some_and(|pane| self.split_slot(tab, pane).is_some());
        let mut items = vec![];
        for (left, split, to) in [
            (true, "Split left", "Move tab to left pane"),
            (false, "Split right", "Move tab to right pane"),
        ] {
            if splits {
                items.push(Item::new(split, Action::Split(tab, left)));
            }
            if self.pane_beside(tab, left).is_some() {
                items.push(Item::new(to, Action::ToPane(tab, left)));
            }
        }
        items
    }
    #[cfg(test)]
    pub(super) fn pane_actions(&self, tab: Tab) -> Vec<SharedString> {
        let items = self.pane_items(tab).into_iter();
        items.map(|item| item.label).collect()
    }
    /// What a tab's own menu offers. Moving acts on the active tab, so those
    /// items are there only for it.
    fn tab_items(&self, tab: Tab, w: &Window, cx: &App) -> Vec<Item> {
        let mut items = vec![
            Item::new("Close tab", Action::Close(tab)),
            Item::new("Copy link", Action::CopyLink(tab)),
        ];
        items.extend(self.pane_items(tab));
        if self.workspace.current().active() == tab {
            if self.can_move_out() {
                items.push(Item::new("Move tab to new window", Action::MoveOut));
            }
            if self.next_window(w, cx).is_some() {
                items.push(Item::new("Move tab to next window", Action::MoveNext));
            }
        }
        items
    }
    fn menu_items(&self, menu: Menu, w: &Window, cx: &App) -> Vec<Item> {
        use self::Action::*;
        match menu {
            Menu::Servers => self
                .profile
                .read(cx)
                .shown()
                .map(|(i, server)| Item::new(server.name.clone(), Server(i)))
                .chain([
                    Item::new("Join or create a server", Ask(AccountRequest::Add)),
                    Item::new("Jump to any server or conversation", Jump),
                ])
                .collect(),
            Menu::Account => self.account_items(cx),
            Menu::Compose(_) => [
                "Upload a file",
                "Share from Drive",
                "Record a voice message",
            ]
            .map(|n| Item::new(n, Fixture))
            .into(),
            Menu::Message(..) => vec![Item::new("Mark unread", Unread)],
            Menu::Tab(tab) => self.tab_items(tab, w, cx),
            Menu::Field => context::field_items(),
            Menu::Tabs(p) => {
                let mut items = vec![];
                let mut add = |pane, group| {
                    let leaf = self.workspace.root().leaf(pane).unwrap();
                    items.extend(
                        leaf.tabs()
                            .iter()
                            .map(|t| Item::new(self.tab_title(*t), Tab(*t, group))),
                    );
                };
                add(p, None);
                let width = self.width(w);
                let columns = self.columns(width);
                if columns.collapsed(width) {
                    for (i, (pane, _)) in columns.iter().enumerate() {
                        if pane != p {
                            let group = if columns.count == 2 {
                                "Other pane"
                            } else {
                                ["Pane 1", "Pane 2", "Pane 3", "Pane 4"][i]
                            };
                            add(pane, Some(group));
                        }
                    }
                }
                if navigation::tabs::compact_strip(self.pane_width(p, w)) {
                    items.push(Item::new("New tab", NewTab));
                    items.push(Item::new("Show in the other pane", ShowOther(p)));
                }
                items
            }
        }
    }
    fn results(&self, new: bool, w: &Window, cx: &App) -> Vec<Item> {
        let q = self.query.read(cx).content.to_lowercase();
        let mut items = vec![];
        for (label, route) in [
            ("engineering", Tab(12)),
            ("Theo Park", THEO),
            ("Mira’s reply to your thread", DESIGN),
            ("Reactions to your message", DESIGN),
            ("Review requests on offline-tiles", GITHUB),
            ("general", GENERAL),
            ("design-review", DESIGN),
            ("Nina Vale", Tab(16)),
            ("Q3 roadmap", ROADMAP),
            ("Field trip itinerary and packing list", NOTES),
            ("Launch board", BOARD),
        ] {
            items.push(Item::new(label, Action::Route(route)))
        }
        if !q.is_empty() {
            for route in [
                INBOX,
                GUIDE,
                MEETINGS,
                CALENDAR,
                GITHUB,
                Tab(11),
                Tab(13),
                Tab(14),
                Tab(15),
                Tab(17),
            ] {
                items.push(Item::new(navigation::title(route), Action::Route(route)));
            }
        }
        items.retain(
            |item| !matches!(item.action, Action::Route(route) if !self.has_sample(route, cx)),
        );
        // Without samples, these are all there is to offer.
        if !q.is_empty() || self.server_info(cx).live {
            let features = features::destinations(&self.server_info(cx).id, cx);
            items.extend(
                features
                    .into_iter()
                    .map(|(label, route)| Item::new(label, Action::Route(route))),
            );
        }
        if !new {
            items.extend(
                self.profile
                    .read(cx)
                    .shown()
                    .filter(|(i, _)| *i != self.server)
                    .map(|(i, server)| Item::new(server.name.clone(), Action::Server(i))),
            );
            if !q.is_empty() {
                items.extend([
                    Item::new("Search workspace", Action::Search),
                    Item::new("Next tab", Action::Cycle(false)),
                    Item::new("Previous tab", Action::Cycle(true)),
                ]);
                items.extend(Self::theme_items());
                if !self.detached {
                    items.extend(self.pane_items(self.workspace.current().active()));
                }
                if self.shared_chat.is_some() {
                    if self.can_move_out() {
                        items.push(Item::new("Move tab to new window", Action::MoveOut));
                    }
                    if self.next_window(w, cx).is_some() {
                        items.push(Item::new("Move tab to next window", Action::MoveNext));
                    }
                    items.push(Item::new("Quit Aulora", Action::Quit));
                }
                if !self.views.closed[self.server].is_empty() {
                    items.push(Item::new("Reopen closed tab", Action::Reopen));
                }
            }
        }
        items.retain(|item| item.label.to_lowercase().contains(&q));
        items
    }
    /// Every open and close of the palette or a menu comes through here, so
    /// that what can be read changes with it and not a frame later.
    pub(super) fn set_popup(&mut self, popup: Option<Popup>, w: &Window) -> Option<Popup> {
        let old = std::mem::replace(&mut self.popup, popup);
        self.set_active(w);
        old
    }
    pub(super) fn dismiss(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.set_popup(None, w) {
            if p.origin.is_rendered(w) {
                w.focus(&p.origin, cx)
            } else {
                w.focus(&self.target(self.workspace.current().active(), cx), cx)
            }
            cx.notify()
        }
    }
    /// Focus that an assistive technology moved out of an open menu and its
    /// button dismisses it, and stays where it went (I-4).
    pub(super) fn dismiss_abandoned_menu(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.popup.as_ref().filter(|p| p.menu.is_some()) else {
            return;
        };
        let inside = |f: FocusHandle| f == p.origin || p.handles.contains(&f);
        if w.focused(cx).is_some_and(|f| !inside(f)) {
            self.set_popup(None, w);
        } else if let Some(Menu::Tabs(pane)) = p.menu {
            // Crossing either threshold changes the list and its focus handles.
            let width = self.width(w);
            let columns = self.columns(width);
            let has = |f: fn(Action) -> bool| p.items.iter().any(|item| f(item.action));
            let grouped = has(|it| matches!(it, Action::Tab(_, Some(_))));
            let compact = has(|it| matches!(it, Action::NewTab));
            if grouped != (columns.count > 1 && columns.collapsed(width))
                || compact != navigation::tabs::compact_strip(self.pane_width(pane, w))
            {
                self.dismiss(w, cx);
            }
        }
    }
    /// Whether the palette covers everything behind it.
    pub(super) fn covered(&self) -> bool {
        self.popup.is_some() && self.menu().is_none()
    }
    pub(super) fn open_menu(
        &mut self,
        menu: Menu,
        last: Option<bool>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Menu::Tabs(pane) = menu {
            self.workspace.focus(pane)
        }
        let items = self.menu_items(menu, w, cx);
        let count = items.len();
        let selected = match menu {
            Menu::Account => 1,
            Menu::Servers => self.server_place(cx),
            Menu::Tabs(p) => {
                let l = self.workspace.root().leaf(p).unwrap();
                l.tabs().iter().position(|t| *t == l.active()).unwrap()
            }
            Menu::Compose(_) | Menu::Message(..) | Menu::Tab(_) | Menu::Field => 0,
        };
        let index = last.map_or(selected, |last| if last { count - 1 } else { 0 });
        let Some(origin) = self.opener_of(menu).map(|o| o.focus.clone()) else {
            return;
        };
        let handles: Vec<_> = (0..count).map(|_| cx.focus_handle()).collect();
        w.focus(&handles[index], cx);
        let popup = Popup {
            menu: Some(menu),
            new: false,
            origin,
            index,
            handles,
            items,
            scroll: matches!(menu, Menu::Tabs(_)).then(|| {
                let scroll = ScrollHandle::new();
                scroll.scroll_to_item(index);
                scroll
            }),
            prefix: String::new(),
            last: Instant::now(),
        };
        self.set_popup(Some(popup), w);
        cx.notify()
    }
    pub(super) fn palette(&mut self, new: bool, w: &mut Window, cx: &mut Context<Self>) {
        let switching = self.popup.is_some() && self.menu().is_none();
        let origin = self
            .popup
            .as_ref()
            .map(|p| p.origin.clone())
            .or_else(|| w.focused(cx))
            .unwrap_or_else(|| self.target(self.workspace.current().active(), cx));
        self.query.update(cx, |f, cx| {
            if switching {
                f.select_all(&input::SelectAll, w, cx)
            } else {
                f.reset(w, cx)
            }
            f.placeholder = if new {
                "Open a conversation or document in a new tab"
            } else {
                "Jump to a conversation, document or server"
            }
            .into()
        });
        let popup = Popup {
            menu: None,
            new,
            origin,
            index: 0,
            handles: vec![],
            items: vec![],
            scroll: Some(ScrollHandle::new()),
            prefix: String::new(),
            last: Instant::now(),
        };
        self.set_popup(Some(popup), w);
        w.focus(&self.query.focus_handle(cx), cx);
        cx.notify()
    }
    fn choose(&mut self, item: Item, m: Modifiers, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = &self.popup else { return };
        if item_ignores(m) {
            return;
        }
        let new = p.new || primary(m);
        let menu = p.menu;
        let compose = matches!(menu, Some(Menu::Compose(_)));
        // A disabled item keeps its menu open.
        if menu.is_some_and(|menu| self.disabled(menu)) {
            return;
        }
        self.dismiss(w, cx);
        match item.action {
            Action::Jump => self.palette(false, w, cx),
            Action::Setting => {
                self.server_list = !self.server_list;
                cx.notify()
            }
            Action::UseTheme(theme) => self.use_theme(theme, cx),
            Action::Server(i) => self.switch_server(i, w, cx),
            Action::Tab(t, _) => self.command(Command::SelectTab(t), w, cx),
            Action::Route(t) => self.visit(t, false, new, m.shift, w, cx),
            Action::Cycle(prev) => self.cycle(prev, w, cx),
            Action::Reopen => self.reopen_tab(w, cx),
            Action::MoveOut => self.move_to_window(cx),
            Action::MoveNext => self.move_to_next_window(w, cx),
            Action::Split(tab, left) => self.split_beside(tab, left, w, cx),
            Action::ToPane(tab, left) => self.move_to_pane(tab, left, w, cx),
            Action::Quit => cx.emit(QuitRequested),
            Action::Ask(request) => cx.emit(request),
            Action::CopyLink(tab) => self.copy_link(tab, cx),
            Action::Close(tab) => self.command(Command::Close(tab), w, cx),
            Action::Edit(edit) => edit.run(w, cx),
            Action::NewTab => self.palette(true, w, cx),
            Action::ShowOther(pane) => self.show_other(pane, w, cx),
            Action::Search => w.focus(&self.search.focus_handle(cx), cx),
            Action::Unread => {
                if let Some(Menu::Message(tab, id)) = menu {
                    self.mark_unread(tab, id, cx);
                }
            }
            Action::Fixture if compose => {
                w.focus(&self.target(self.workspace.current().active(), cx), cx)
            }
            _ => {}
        }
    }
    fn popup_items(&self, w: &Window, cx: &App) -> Vec<Item> {
        let popup = self.popup.as_ref().unwrap();
        if popup.menu.is_some() {
            popup.items.clone()
        } else {
            self.results(popup.new, w, cx)
        }
    }
    pub(super) fn popup_key(
        &mut self,
        key: &str,
        m: Modifiers,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let menu = self.menu();
        if menu.is_some() && dismiss_key(key, m) {
            self.dismiss(w, cx);
            return false;
        }
        let items = self.popup_items(w, cx);
        let p = self.popup.as_mut().unwrap();
        let n = items.len().max(1);
        let plain = m == Modifiers::default();
        let prefix = p.last.elapsed() < Duration::from_millis(500) && !p.prefix.is_empty();
        match key {
            "escape" if plain => self.dismiss(w, cx),
            "down" | "up" if plain => {
                p.index = (p.index + if key == "down" { 1 } else { n - 1 }) % n
            }
            "home" | "end" if menu.is_some() && plain => {
                p.index = if key == "home" { 0 } else { n - 1 }
            }
            "space" if menu.is_some() && plain && !prefix => {
                let item = items[p.index].clone();
                self.choose(item, m, w, cx)
            }
            "enter"
                if plain || menu.is_none() && (modified(m, m.shift) || m == Modifiers::shift()) =>
            {
                if let Some(item) = items.get(p.index) {
                    self.choose(item.clone(), m, w, cx)
                }
            }
            _ if menu.is_some() && plain && (key.len() == 1 || key == "space") => {
                p.type_ahead(key, prefix, &items);
            }
            _ => {}
        }
        if let Some(p) = &self.popup {
            if let Some(scroll) = &p.scroll {
                scroll.scroll_to_item(p.index);
            }
            if let Some(handle) = p.handles.get(p.index) {
                w.focus(handle, cx)
            }
        }
        cx.notify();
        true
    }
}
mod context;
mod feature;
pub use feature::{ContextMenu, MenuEntry, asks_for_menu};
mod render;
#[cfg(test)]
pub(crate) use render::TEST_RING;

#[cfg(test)]
#[core::prelude::v1::test]
fn jump_scrolls_to_the_wrapped_selection_and_back_on_filtering() {
    let (mut view, shell) = crate::tests::shell();
    view.simulate_resize(size(px(1100.), px(540.)));
    view.update(|w, cx| shell.update(cx, |s, cx| s.palette(false, w, cx)));
    view.simulate_keystrokes("a up");
    view.run_until_parked();
    let scroll = view.read(|cx| {
        shell
            .read(cx)
            .popup
            .as_ref()
            .unwrap()
            .scroll
            .clone()
            .unwrap()
    });
    assert!(scroll.offset().y < px(0.));
    assert!(scroll.offset().y + scroll.max_offset().y <= px(8.));
    view.simulate_keystrokes("backspace");
    view.run_until_parked();
    assert_eq!(scroll.offset().y, px(0.));
}
