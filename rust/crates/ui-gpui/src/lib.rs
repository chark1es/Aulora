//! M0a desktop shell. No transport, authentication or document editing.
mod assets;
mod chat;
mod commands;
mod document;
mod drafts;
mod fixture;
mod input;
mod layout;
mod navigation;
mod overlay;
use overlay::{Menu, Popup};
mod replay;
mod splits;
#[cfg(test)]
mod tests;
mod thread;
mod trace;

pub use trace::report_build_info;

use assets::{art, icon};
use aulora_tokens::{self as t, Color, Size as FontSize, Weight};
use aulora_workspace::{Axis, LeafId as Pane, Node, TabId as Tab, Workspace};
use fixture::*;
use gpui::{prelude::*, *};
use std::collections::HashMap;

type Control = Stateful<Div>;
fn c(color: Color) -> Rgba {
    rgb(color.0)
}
fn s(units: u16) -> Pixels {
    px(t::space(units))
}
fn fs(size: FontSize) -> Pixels {
    px(size as u8 as f32)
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
fn control(id: &'static str, name: impl Into<SharedString>) -> Control {
    row()
        .id(id)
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
        .focus_visible(|x| x.shadow(ring()))
}
fn ring() -> Vec<BoxShadow> {
    [(4., t::FOCUS), (2., t::SURFACE_1)]
        .map(|(spread, color)| {
            BoxShadow::new(px(0.), px(0.), c(color).into()).spread_radius(px(spread))
        })
        .into()
}
fn elevation() -> Vec<BoxShadow> {
    vec![BoxShadow::new(px(0.), px(4.), rgba(t::SHADOW_RGBA).into()).blur_radius(px(8.))]
}
fn button(id: &'static str, glyph: &str) -> Control {
    tinted_button(id, glyph, t::SURFACE_3)
}
fn disabled_button(stable: SharedString, id: &'static str, glyph: &str) -> Control {
    row()
        .id(id)
        .stable(stable)
        .role(Role::Button)
        .aria_label(id)
        .a11y_synthetic_children(document::disable)
        .size(s(7))
        .flex_none()
        .justify_center()
        // 01g `button[disabled]`: muted ink, no hover, no dimming.
        .child(icon(glyph).text_color(c(t::TEXT_MUTED)))
}
fn tinted_button(id: &'static str, glyph: &str, hover: Color) -> Control {
    ink_button(id, glyph, hover, t::RAIL_TEXT)
}
fn muted_button(id: &'static str, glyph: &str) -> Control {
    ink_button(id, glyph, t::SURFACE_3, t::TEXT_MUTED)
}
fn ink_button(id: &'static str, glyph: &str, hover: Color, ink: Color) -> Control {
    // GPUI SVGs keep their own color, so the glyph follows hover explicitly,
    // as 01g's currentColor icons do.
    control(id, id)
        .group("icon-button")
        .hover(|x| x.bg(c(hover)).text_color(c(t::TEXT)))
        .size(s(7))
        .child(
            icon(glyph)
                .text_color(c(ink))
                .group_hover("icon-button", |x| x.text_color(c(t::TEXT))),
        )
}
fn avatar(name: &str, units: u16) -> Img {
    art(name).size(s(units)).rounded_full()
}
fn portraits(names: &[&str], units: u16) -> Div {
    // 01g .viewers: a 2px surface 1 cutout and a 4px overlap.
    row().pl(s(1)).children(names.iter().map(|n| {
        div()
            .ml(-s(1))
            .rounded_full()
            .shadow(vec![
                BoxShadow::new(px(0.), px(0.), c(t::SURFACE_1).into()).spread_radius(px(2.)),
            ])
            .child(avatar(n, units))
    }))
}

pub fn init(cx: &mut App) {
    assets::fonts(cx);
    input::bind(cx);
}
struct Session {
    workspace: Workspace,
    ratio: f32,
    memory: HashMap<Pane, FocusHandle>,
    empty: bool,
}
#[derive(Default)]
struct Views {
    tabs: HashMap<Tab, FocusHandle>,
    closes: HashMap<Tab, FocusHandle>,
    routes: HashMap<Tab, Tab>,
    editors: HashMap<Tab, drafts::Editor>,
    drafts: HashMap<drafts::DraftKey, SharedString>,
    papers: HashMap<Tab, (FocusHandle, ScrollHandle)>,
    history: HashMap<Tab, (Vec<Tab>, Vec<Tab>)>,
    next_id: u64,
    toggles: HashMap<Tab, FocusHandle>,
    previews: HashMap<Tab, FocusHandle>,
    hidden: std::collections::HashSet<Tab>,
    filters: HashMap<Tab, Entity<input::TextInput>>,
    collapsed: std::collections::HashSet<(Tab, &'static str)>,
    timelines: HashMap<Tab, chat::Timeline>,
}
pub struct Shell {
    workspace: Workspace,
    saved_ratio: f32,
    panes: HashMap<Pane, FocusHandle>,
    memory: HashMap<Pane, FocusHandle>,
    mru: Vec<Tab>,
    detached: bool,
    open_button: FocusHandle,
    popup: Option<Popup>,
    query: Entity<input::TextInput>,
    search: Entity<input::TextInput>,
    views: Views,
    openers: HashMap<Menu, FocusHandle>,
    server: usize,
    sessions: HashMap<usize, Session>,
    directory_overlay: Option<Tab>,
    call: bool,
    muted: bool,
    deafened: bool,
    announcement: &'static str,
    divider: FocusHandle,
    paper: FocusHandle,
    tick: thread::Endpoint,
    anchor: thread::Endpoint,
    anchor_focus: FocusHandle,
    document_scroll: ScrollHandle,
    input: Entity<input::TextInput>,
    messages: Vec<chat::Message>,
    incoming: bool,
    prepended: bool,
    server_list: bool,
    resizing: Option<splits::Split>,
    nested: [FocusHandle; 6],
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
    fn menu_handles(cx: &App) -> HashMap<Menu, FocusHandle> {
        [
            Menu::Servers,
            Menu::Elsewhere,
            Menu::Account,
            Menu::Tabs(CHAT),
            Menu::Tabs(DRIVE),
            Menu::Tabs(Pane(2)),
            Menu::Tabs(Pane(3)),
        ]
        .into_iter()
        .map(|m| (m, cx.focus_handle().tab_stop(true)))
        .collect()
    }
    fn observe_popups(window: &mut Window, cx: &mut Context<Self>) -> Entity<input::TextInput> {
        let query = input::field(cx, "query", "Jump to");
        cx.observe(&query, |this, _, cx| {
            if let Some(popup) = &mut this.popup {
                popup.index = 0;
            }
            cx.notify()
        })
        .detach();
        cx.observe_window_activation(window, |this, w, cx| {
            if !w.is_window_active() && this.menu().is_some() {
                this.dismiss(w, cx);
            }
        })
        .detach();
        query
    }
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let panes = Self::pane_handles(window, cx);
        let input = input::input(cx, "Message #design-review");
        window.focus(&input.focus_handle(cx), cx);
        let messages = chat::fixture();
        let mut shell = Self {
            workspace: fixture::workspace(),
            saved_ratio: INITIAL_RATIO,
            panes,
            memory: HashMap::new(),
            mru: vec![DESIGN, ROADMAP],
            detached: false,
            open_button: cx.focus_handle().tab_stop(true),
            popup: None,
            query: Self::observe_popups(window, cx),
            search: input::field(cx, "search", "Search Ridgeline Studio"),
            views: Views::default(),
            openers: Self::menu_handles(cx),
            server: 0,
            sessions: HashMap::new(),
            directory_overlay: None,
            call: true,
            muted: false,
            deafened: false,
            announcement: "",
            input,
            divider: cx.focus_handle().tab_stop(true),
            paper: cx.focus_handle().tab_stop(true),
            tick: Default::default(),
            anchor: Default::default(),
            anchor_focus: cx.focus_handle().tab_stop(true),
            document_scroll: ScrollHandle::new(),
            messages,
            incoming: false,
            prepended: false,
            server_list: false,
            resizing: None,
            nested: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            trace: trace::Trace::from_env(),
            observer: None,
        };
        for i in 0..=10 {
            shell.allocate(Tab(i), cx);
        }
        shell
    }
    fn offset(&self) -> f32 {
        t::RAIL_WIDTH
            + if self.server_list {
                t::SERVER_WIDTH
            } else {
                0.
            }
    }
    fn width(&self, w: &Window) -> f32 {
        (w.viewport_size().width.as_f32() - self.offset()).max(1.)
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
        let scroll = if self.paper.is_focused(w) {
            &self.document_scroll
        } else if let Some((_, scroll)) = self
            .views
            .papers
            .values()
            .find(|(focus, _)| focus.is_focused(w))
        {
            scroll
        } else {
            return false;
        };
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
            // nosemgrep: rust.lang.security.args.args
            "f10" if std::env::args().any(|s| s == "--reader") => {
                if let Some(snapshot) = w.debug_a11y_tree_json().filter(|_| w.is_a11y_active()) {
                    println!("{snapshot}");
                } else {
                    eprintln!("Accessibility inactive. Enable the platform reader first.");
                }
            }
            "f8" | "f9" if self.input.focus_handle(cx).is_focused(w) => {
                self.reader_message(key == "f8", cx)
            }
            _ => return false,
        }
        true
    }
}
