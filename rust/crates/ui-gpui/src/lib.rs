//! M0a desktop shell. Optional synthetic M0b stream.
#[cfg(target_os = "linux")]
mod activation;
mod assets;
mod board;
mod chat;
mod commands;
mod cover;
pub use cover::{AccountRequest, end_word};
pub mod diagnostics;
mod dialog;
#[cfg(target_os = "linux")]
pub use activation::activate_with;
pub use dialog::{use_own_dialogs, withdraw_question};
mod document;
mod drafts;
pub mod features;
mod fields;
pub use fields::Field;
mod fixture;
#[cfg(feature = "fixtures")]
pub mod fixtures;
mod input;
pub mod kit;
mod layout;
mod lookup;
mod menus;
pub use menus::{
    Call, CallRequest, CallState, MenuState, RunCommand, bind_menu_keys, dock_menu, menu_bar,
};
mod navigation;
mod notes;
mod overlay;
mod schedule;
pub mod settings;
pub use commands::{CloseRequested, QuitRequested, Which, Work};
pub use overlay::{ContextMenu, MenuEntry, asks_for_menu};
use overlay::{Menu, Opener, Popup};
mod preview;
pub mod profile;
mod replay;
mod restore;
pub use restore::{MAX_LAYOUT, MoveToWindow, without_servers};
pub mod rows;
use rows::{ListState, list};
mod scale;
pub use scale::{MAX_TEXT, MIN_TEXT, TEXT_SIZES, set_text_size};
use scale::{d, zoom};
mod splits;
#[cfg(test)]
mod tests;
mod theme;
mod thread;
mod trace;
mod transfer;
use transfer::{DragTab, Landing};

pub use theme::ThemeChosen;
pub use trace::report_build_info;

use assets::{art, icon};
use aulora_tokens::{self as t, Color, Scheme, Size as FontSize, Theme, Translucent, Weight};
use aulora_workspace::{Axis, LeafId as Pane, Node, TabId as Tab, Workspace};
use fixture::*;
use gpui::{prelude::*, *};
use std::collections::HashMap;

type Control = Stateful<Div>;
/// The palette a view draws with. Helpers take it as an argument, so no part
/// of a window can draw another theme.
type Colors = &'static t::Palette;
fn c(color: Color) -> Rgba {
    rgb(color.0)
}
fn ca(color: Translucent) -> Rgba {
    rgba(color.0)
}
fn s(units: u16) -> Pixels {
    d(t::space(units))
}
fn fs(size: FontSize) -> Pixels {
    d(size as u8 as f32)
}
fn weight(weight: Weight) -> FontWeight {
    FontWeight(weight as u16 as f32)
}
fn row() -> Div {
    div().flex().items_center()
}
fn col() -> Div {
    div().flex().flex_col()
}
fn spacer() -> Div {
    div().flex_1()
}
fn label(text: impl Into<SharedString>) -> Div {
    div().child(text.into()).whitespace_nowrap()
}
fn tiny(text: impl Into<SharedString>) -> Div {
    label(text).text_size(fs(FontSize::Tiny))
}
fn bold(text: impl Into<SharedString>) -> Div {
    label(text).font_weight(weight(Weight::Bold))
}
fn heading(text: impl Into<SharedString>) -> Div {
    bold(text)
        .font_family(t::DISPLAY)
        .text_size(fs(FontSize::Head))
}
fn channel_title(id: &'static str, name: &'static str) -> Control {
    heading(name)
        .id(id)
        .stable(id)
        .role(Role::Heading)
        .aria_level(1)
        .aria_label(name)
}
trait SemanticId {
    fn stable(self, id: impl Into<SharedString>) -> Self;
}
impl SemanticId for Control {
    fn stable(self, id: impl Into<SharedString>) -> Self {
        let element = self.accessibility_id(id);
        // Expose author_id to tests. GPUI 0.3 omits it from debug JSON.
        #[cfg(test)]
        let element = element.a11y_synthetic_children(|builder| mirror_id(builder.parent_node()));
        element
    }
}
#[cfg(test)]
fn mirror_id(node: &mut accesskit::Node) {
    node.set_tooltip(node.author_id().unwrap().to_owned());
}
fn control(colors: Colors, id: impl Into<SharedString>, name: impl Into<SharedString>) -> Control {
    let id = id.into();
    row()
        .id(id.clone())
        .stable(id)
        .role(Role::Button)
        .aria_label(name)
        .focusable()
        .tab_stop(true)
        .cursor_pointer()
        .justify_center()
        .rounded(s(1))
        .flex_none()
        .border_1()
        .border_color(transparent_black())
        .focus_visible(|x| x.shadow(ring(colors)))
}
fn ring(colors: Colors) -> Vec<BoxShadow> {
    [(4., colors.focus), (2., colors.surface_1)]
        .map(|(spread, color)| {
            BoxShadow::new(px(0.), px(0.), c(color).into()).spread_radius(px(spread))
        })
        .into()
}
fn elevation(colors: Colors) -> Vec<BoxShadow> {
    vec![BoxShadow::new(px(0.), px(4.), ca(colors.shadow).into()).blur_radius(px(8.))]
}
fn button(colors: Colors, id: &'static str, glyph: &str) -> Control {
    tinted_button(colors, id, glyph, colors.surface_3)
}
fn disabled_button(colors: Colors, stable: SharedString, id: &'static str, glyph: &str) -> Control {
    row()
        .id(id)
        .stable(stable)
        .role(Role::Button)
        .aria_label(id)
        .a11y_synthetic_children(document::disable)
        .size(s(7))
        .flex_none()
        .justify_center()
        .child(icon(colors, glyph).text_color(c(colors.control)))
}
fn tinted_button(colors: Colors, id: &'static str, glyph: &str, hover: Color) -> Control {
    ink_button(colors, id, glyph, hover, colors.rail_text)
}
fn muted_button(colors: Colors, id: &'static str, glyph: &str) -> Control {
    ink_button(colors, id, glyph, colors.surface_3, colors.text_muted)
}
fn ink_button(colors: Colors, id: &'static str, glyph: &str, hover: Color, ink: Color) -> Control {
    // GPUI SVGs keep their own color, so the glyph follows hover explicitly,
    // as 01g's currentColor icons do.
    control(colors, id, id)
        .group("icon-button")
        .hover(|x| x.bg(c(hover)).text_color(c(colors.text)))
        .size(s(7))
        .child(
            icon(colors, glyph)
                .text_color(c(ink))
                .group_hover("icon-button", |x| x.text_color(c(colors.text))),
        )
}
fn avatar(name: &str, units: u16) -> Img {
    art(name).size(s(units)).rounded_full()
}
/// Call once, before opening a window or registering features.
pub fn init(cx: &mut App) {
    assets::fonts(cx);
    input::bind(cx);
    settings::init(cx);
}
struct Session {
    workspace: Workspace,
    ratio: f32,
    memory: HashMap<Pane, FocusHandle>,
    empty: bool,
}
#[derive(Default)]
struct Views {
    reviews: HashMap<Tab, usize>,
    boards: HashMap<Tab, board::View>,
    notes: HashMap<Tab, notes::View>,
    schedules: HashMap<Tab, schedule::View>,
    tabs: HashMap<Tab, FocusHandle>,
    closes: HashMap<Tab, FocusHandle>,
    routes: HashMap<Tab, Tab>,
    /// What screens have named their tabs. See [`Shell::tab_title`].
    titles: HashMap<Tab, SharedString>,
    screens: HashMap<Tab, std::rc::Rc<dyn features::Screen>>,
    /// Which screen each tab has now, by a number that is never used again.
    mounts: HashMap<Tab, u64>,
    mounted: u64,
    editors: HashMap<Tab, drafts::Editor>,
    drafts: HashMap<drafts::DraftKey, SharedString>,
    replies: HashMap<drafts::DraftKey, SharedString>,
    local_history: HashMap<drafts::DraftKey, aulora_chat::History>,
    edits: HashMap<(Tab, drafts::DraftKey), chat::Edit>,
    papers: HashMap<Tab, document::Paper>,
    history: HashMap<Tab, (Vec<Tab>, Vec<Tab>)>,
    closed: Vec<Vec<commands::ClosedTab>>,
    next_id: u64,
    toggles: HashMap<Tab, FocusHandle>,
    previews: HashMap<Tab, FocusHandle>,
    hidden: std::collections::HashSet<Tab>,
    filters: HashMap<Tab, Entity<input::TextInput>>,
    finds: HashMap<Tab, lookup::Find>,
    collapsed: std::collections::HashSet<(Tab, &'static str)>,
    timelines: HashMap<Tab, chat::Timeline>,
}
#[derive(Default)]
struct Feedback {
    generation: u64,
    announcement: &'static str,
    repeating: bool,
    /// The generation a live frame last rendered.
    drawn: u64,
    toast: Option<&'static str>,
}
pub struct Shell {
    workspace: Workspace,
    saved_ratio: f32,
    panes: HashMap<Pane, FocusHandle>,
    memory: HashMap<Pane, FocusHandle>,
    mru: Vec<Tab>,
    detached: bool,
    /// The window is in front of the other apps, and not minimized.
    looked_at: bool,
    open_button: FocusHandle,
    popup: Option<Popup>,
    query: Entity<input::TextInput>,
    search: Entity<input::TextInput>,
    lookup: lookup::Search,
    copies: lookup::Copies,
    views: Views,
    shared_chat: Option<Entity<drafts::SharedChat>>,
    profile: Entity<profile::Profile>,
    boards: Entity<Vec<aulora_board::Board>>,
    notes: Entity<Vec<aulora_notes::Notes>>,
    schedules: Entity<Vec<aulora_schedule::Schedule>>,
    move_pending: bool,
    /// Unsaved work that someone has agreed to lose.
    let_go: Vec<commands::Work>,
    /// What had the keyboard when the window closed.
    rested: Option<FocusHandle>,
    /// The question about unsaved work is on screen, so don't ask it twice.
    asking: bool,
    /// The pane command came from an arrow key, which stops at the edge.
    arrow_pane: bool,
    /// The next frame moves focus to the active tab, whose place was taken.
    refocus: bool,
    /// Another server took the place of one that has gone, which the window's
    /// title and focus don't know yet.
    arrived: bool,
    /// Covers everything that this window shows.
    cover: Option<cover::Cover>,
    /// What stands in the place of the panes of a server. See [`Shell::set_stand_in`].
    stand_ins: HashMap<SharedString, cover::StandIn>,
    /// Lies over the corner, also over a cover. See [`Shell::set_float`].
    float: Option<AnyView>,
    /// The server that was on screen when the app ended, until someone is signed
    /// in to it again.
    wanted: Option<SharedString>,
    /// The key is being held down, so this is a repeat of it.
    held: bool,
    /// The system draws the window's buttons, as macOS does.
    system_buttons: bool,
    openers: HashMap<Menu, Opener>,
    /// Where a right click opened a menu, and the element it returns to.
    context: Opener,
    server: usize,
    sessions: HashMap<usize, Session>,
    /// The saved lines of servers that weren't there when it was restored.
    absent: Vec<String>,
    directory_overlay: Option<Tab>,
    /// Shared by every window, like the profile. There is one call at a time.
    call: Entity<menus::CallNow>,
    /// Space is held down for push-to-talk.
    talking: bool,
    feedback: Feedback,
    divider: FocusHandle,
    tick: thread::Endpoint,
    anchor: thread::Endpoint,
    input: Entity<input::TextInput>,
    live: Option<chat::Connection>,
    messages: Vec<chat::Message>,
    // Session sends follow the common fixture, separately for each server.
    reactions: Entity<chat::Reactions>,
    design_tail: Vec<Vec<chat::Message>>,
    /// A run with `--reader`, whose keys insert invented messages.
    reader: bool,
    incoming: bool,
    prepended: bool,
    server_list: bool,
    tiles: [FocusHandle; FEATURES.len()],
    rail_column: navigation::Column,
    server_tiles: Vec<FocusHandle>,
    join_server: FocusHandle,
    server_column: navigation::Column,
    theme: Theme,
    /// What the operating system uses, kept current for [`Theme::System`].
    system: Scheme,
    resizing: Option<splits::Split>,
    nested: [FocusHandle; 6],
    #[cfg(test)]
    frames: usize,
    trace: Option<trace::Trace>,
    observer: Option<replay::Observer>,
}

impl Shell {
    pub fn open(window: &mut Window, cx: &mut App) -> Entity<Self> {
        window.set_window_title("Aulora · Ridgeline Studio");
        let shell = cx.new(|cx| Self::new(window, cx));
        // Select local focus observation.
        // nosemgrep: rust.lang.security.args.args
        if std::env::args().any(|s| s == "--focus-observe") {
            replay::listen(shell.clone(), window, cx);
        // Select the scripted focus fixture.
        // nosemgrep: rust.lang.security.args.args
        } else if std::env::args().any(|s| s == "--focus-replay") {
            replay::start(shell.clone(), window, cx);
        }
        shell
    }

    fn pane_handles(window: &mut Window, cx: &mut Context<Self>) -> HashMap<Pane, FocusHandle> {
        let mut panes = HashMap::new();
        for id in [CHAT, DRIVE, Pane(2), Pane(3)] {
            let handle = cx.focus_handle();
            cx.on_focus_in(&handle, window, move |this, _, cx| {
                this.workspace.focus(id);
                cx.notify();
            })
            .detach();
            panes.insert(id, handle);
        }
        panes
    }
    fn menu_handles(cx: &App) -> HashMap<Menu, Opener> {
        [
            Menu::Servers,
            Menu::Account,
            Menu::Tabs(CHAT),
            Menu::Tabs(DRIVE),
            Menu::Tabs(Pane(2)),
            Menu::Tabs(Pane(3)),
        ]
        .into_iter()
        .map(|m| (m, Opener::new(cx)))
        .collect()
    }
    fn observe_popups(window: &mut Window, cx: &mut Context<Self>) -> Entity<input::TextInput> {
        let query = input::field(cx, "query", "Jump to");
        cx.observe(&query, |this, query, cx| {
            if let Some(popup) = &mut this.popup {
                popup.reset_results();
            }
            if this.covered() {
                let phrase = query.read(cx).content.clone();
                let server = this.server_info(cx).id.clone();
                // A feature can ask the window something.
                cx.defer(move |cx| features::look_up(&server, &phrase, cx));
            }
            cx.notify()
        })
        .detach();
        cx.observe_window_activation(window, |this, w, cx| {
            if !w.is_window_active() {
                this.lookup.left();
                this.stop_talking(cx);
                if this.menu().is_some() {
                    this.dismiss(w, cx);
                }
            }
            this.follow_looks(w, cx);
            this.live_activation(w, cx);
        })
        .detach();
        cx.observe_window_visibility(window, |this, _, w, cx| this.follow_looks(w, cx))
            .detach();
        query
    }
    /// Tells the features when somebody begins or ceases to look at this window.
    fn follow_looks(&mut self, w: &Window, cx: &mut Context<Self>) {
        let looks = w.is_window_active() && w.is_visible();
        if std::mem::replace(&mut self.looked_at, looks) != looks {
            cx.notify();
        }
    }
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let panes = Self::pane_handles(window, cx);
        let input = input::composer(cx, "Message #design-review");
        window.focus(&input.focus_handle(cx), cx);
        let live = chat::Connection::open(cx);
        let trace = trace::Trace::from_env();
        let messages = if live.is_some() {
            vec![]
        } else if trace.as_ref().is_some_and(trace::Trace::long) {
            chat::long_history(chat::LONG)
        } else {
            chat::fixture()
        };
        let mut shell = Self {
            workspace: fixture::workspace(),
            saved_ratio: INITIAL_RATIO,
            panes,
            memory: HashMap::new(),
            mru: vec![DESIGN, ROADMAP],
            detached: false,
            looked_at: window.is_window_active() && window.is_visible(),
            open_button: cx.focus_handle().tab_stop(true),
            popup: None,
            query: Self::observe_popups(window, cx),
            search: Self::search_field(window, cx),
            lookup: lookup::Search::default(),
            copies: Default::default(),
            views: Views::default(),
            shared_chat: None,
            profile: cx.new(|_| profile::Profile::default()),
            boards: cx.new(|_| Default::default()),
            notes: cx.new(|_| Default::default()),
            schedules: cx.new(|_| Default::default()),
            move_pending: false,
            asking: false,
            let_go: Vec::new(),
            rested: None,
            arrow_pane: false,
            refocus: false,
            arrived: false,
            cover: None,
            stand_ins: HashMap::new(),
            float: None,
            wanted: None,
            held: false,
            system_buttons: false,
            openers: Self::menu_handles(cx),
            context: Opener::new(cx),
            server: 0,
            sessions: HashMap::new(),
            absent: Vec::new(),
            directory_overlay: None,
            // The sample starts in one.
            call: cx.new(|_| menus::CallNow {
                state: CallState {
                    active: true,
                    ..Default::default()
                },
                real: None,
            }),
            talking: false,
            feedback: Feedback::default(),
            input,
            divider: cx.focus_handle().tab_stop(true),
            tick: Default::default(),
            anchor: Default::default(),
            reactions: cx.new(|_| Default::default()),
            design_tail: Default::default(),
            messages,
            live,
            // Select the reader diagnosis.
            // nosemgrep: rust.lang.security.args.args
            reader: std::env::args().any(|s| s == "--reader"),
            incoming: false,
            prepended: false,
            server_list: false,
            tiles: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            rail_column: Default::default(),
            server_tiles: Vec::new(),
            join_server: cx.focus_handle().tab_stop(true),
            server_column: Default::default(),
            theme: Theme::default(),
            system: Self::observe_system(window, cx),
            resizing: None,
            nested: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            #[cfg(test)]
            frames: 0,
            trace,
            observer: None,
        };
        shell.fit_servers(SERVERS.len(), cx);
        shell.observe_work(cx);
        cx.on_focus_lost(window, Self::focus_lost).detach();
        for i in 0..=10 {
            shell.allocate(Tab(i), cx);
        }
        shell
            .views
            .history
            .insert(DESIGN, (vec![GENERAL], Vec::new()));
        shell
    }
    // Models are shared by the windows in this desktop session. Each tab
    // keeps its own selection, filter, editor and scroll position.
    fn observe_work(&self, cx: &mut Context<Self>) {
        cx.observe(&self.reactions, |_, _, cx| cx.notify()).detach();
        cx.observe(&self.call, |_, _, cx| cx.notify()).detach();
        cx.observe(&self.profile, |shell, _, cx| {
            shell.follow_profile(cx);
            cx.notify();
        })
        .detach();
        cx.observe(&self.boards, Self::work_changed).detach();
        cx.observe(&self.notes, |shell, notes, cx| {
            shell.refresh_note_editors(cx);
            shell.work_changed(notes, cx);
        })
        .detach();
        cx.observe(&self.schedules, Self::work_changed).detach();
    }
    fn work_changed<T: 'static>(&mut self, _: Entity<T>, cx: &mut Context<Self>) {
        self.lookup.dirty = true;
        cx.notify();
    }

    // Panes are laid out in design units, which `d` turns into pixels, so that
    // larger text folds panes the way a narrower window does.
    fn offset(&self) -> f32 {
        t::RAIL_WIDTH
            + if self.server_list {
                t::SERVER_WIDTH
            } else {
                0.
            }
    }
    fn width(&self, w: &Window) -> f32 {
        (w.viewport_size().width.as_f32() / zoom() - self.offset()).max(1.)
    }
    #[cfg(test)]
    fn resize(&mut self, left: f32, w: &Window, cx: &mut Context<Self>) {
        self.workspace.resize(left, self.width(w));
        cx.notify()
    }
    fn end_resize(&mut self, event: &MouseUpEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.resizing.take().is_some() {
            cx.notify();
            self.record("up", event.position, w, cx);
        }
    }
    fn scroll_document(&self, key: &str, w: &Window, cx: &mut Context<Self>) -> bool {
        let Some(paper) = self.views.papers.values().find(|p| p.focus.is_focused(w)) else {
            return false;
        };
        let scroll = &paper.scroll;
        let distance = if key.starts_with("page") {
            scroll.bounds().size.height
        } else {
            s(10)
        };
        let mut offset = scroll.offset();
        offset.y += if key.ends_with("up") {
            distance
        } else {
            -distance
        };
        scroll.set_offset(offset);
        cx.notify();
        true
    }
    fn diagnostic(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        match key {
            "f7" if self.input.focus_handle(cx).is_focused(w)
                // Enable the local IME recording shortcut.
                // nosemgrep: rust.lang.security.args.args
                && std::env::args().any(|s| s == "--ime-replay") =>
            {
                self.input
                    .update(cx, |field, cx| field.record_composition(w, cx))
            }
            // Print a diagnostic for the active accessibility tree.
            "f10" if self.reader => {
                if let Some(snapshot) = w.debug_a11y_tree_json().filter(|_| w.is_a11y_active()) {
                    println!("{snapshot}");
                } else {
                    eprintln!("Accessibility inactive. Enable the platform reader first.");
                }
            }
            // Only in the offline fixture. A live row needs a delivery state.
            "f8" | "f9"
                if self.reader
                    && self.live.is_none()
                    && self.input.focus_handle(cx).is_focused(w) =>
            {
                self.reader_message(key == "f8", cx)
            }
            _ => return false,
        }
        true
    }
}
