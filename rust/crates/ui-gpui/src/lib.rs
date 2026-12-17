//! M0a desktop shell. No transport, authentication or document editing.
mod assets;
mod chat;
mod document;
mod fixture;
mod input;
mod layout;
mod navigation;
mod replay;
#[cfg(test)]
mod tests;
mod trace;

pub use trace::report_build_info;

use assets::{art, icon};
use aulora_tokens::{self as t, Color, Size as FontSize, Weight};
use aulora_workspace::{Axis, LeafId as Pane, MIN_PANE, Node, TabId as Tab, Workspace};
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
        .focus(|x| x.shadow(ring()))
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
    control(id, id)
        .hover(|x| x.bg(c(t::SURFACE_3)).text_color(c(t::TEXT)))
        .size(s(7))
        .child(icon(glyph))
}
fn avatar(name: &str, units: u16) -> Img {
    art(name).size(s(units)).rounded_full()
}
fn portraits(names: &[&str], units: u16) -> Div {
    row().pl(s(2)).children(names.iter().map(|n| {
        div()
            .ml(-s(2))
            .rounded_full()
            .border_1()
            .border_color(c(t::CHAT))
            .child(avatar(n, units))
    }))
}

pub fn init(cx: &mut App) {
    assets::fonts(cx);
    input::bind(cx);
}
pub struct Shell {
    workspace: Workspace,
    saved_ratio: f32,
    panes: HashMap<Pane, FocusHandle>,
    tabs: HashMap<Tab, FocusHandle>,
    closes: HashMap<Tab, FocusHandle>,
    strips: HashMap<Pane, ScrollHandle>,
    divider: FocusHandle,
    paper: FocusHandle,
    document_scroll: ScrollHandle,
    input: Entity<input::TextInput>,
    general: Entity<input::TextInput>,
    previews: HashMap<Tab, FocusHandle>,
    timeline: ListState,
    messages: Vec<chat::Message>,
    incoming: bool,
    prepended: bool,
    rows: Vec<FocusHandle>,
    sidebar: bool,
    resizing: bool,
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
        for id in [CHAT, DRIVE] {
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
    fn tab_handles(window: &mut Window, cx: &mut Context<Self>) -> HashMap<Tab, FocusHandle> {
        let tab_ids = [DESIGN, BOARD, GENERAL, NOTES, ROADMAP, GUIDE];
        tab_ids
            .into_iter()
            .map(|id| {
                let handle = cx.focus_handle().tab_stop(true);
                cx.on_focus(&handle, window, move |this, _, cx| {
                    let pane = id.pane();
                    if let Some(index) = this
                        .workspace
                        .root()
                        .leaf(pane)
                        .and_then(|leaf| leaf.tabs().iter().position(|tab| *tab == id))
                    {
                        this.strips[&pane].scroll_to_item(index);
                        cx.notify()
                    }
                })
                .detach();
                (id, handle)
            })
            .collect()
    }
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let panes = Self::pane_handles(window, cx);
        let strips: HashMap<_, _> = [CHAT, DRIVE]
            .into_iter()
            .map(|p| (p, ScrollHandle::new()))
            .collect();
        let tabs = Self::tab_handles(window, cx);
        let closes = Self::tab_handles(window, cx);
        let input = input::input(cx, "Message #design-review");
        window.focus(&input.focus_handle(cx), cx);
        let messages = chat::fixture();
        let rows: Vec<_> = messages
            .iter()
            .map(|_| cx.focus_handle().tab_stop(true))
            .collect();
        let timeline = ListState::new(0, ListAlignment::Bottom, px(120.));
        timeline.splice_focusable(0..0, rows.iter().cloned().map(Some));
        Self {
            workspace: fixture::workspace(),
            saved_ratio: INITIAL_RATIO,
            panes,
            tabs,
            closes,
            strips,
            input,
            general: input::input(cx, "Message #general"),
            previews: [BOARD, NOTES, GUIDE]
                .into_iter()
                .map(|tab| (tab, cx.focus_handle().tab_stop(true)))
                .collect(),
            divider: cx.focus_handle().tab_stop(true),
            paper: cx.focus_handle().tab_stop(true),
            document_scroll: ScrollHandle::new(),
            timeline,
            messages,
            incoming: false,
            prepended: false,
            rows,
            sidebar: true,
            resizing: false,
            trace: trace::Trace::from_env(),
            observer: None,
        }
    }

    fn activate(&mut self, tab: Tab) {
        let id = tab.pane();
        if self.workspace.root().leaf(id).is_none() {
            self.workspace.split_leaf(
                self.workspace.focused(),
                id,
                tab,
                Axis::Horizontal,
                self.saved_ratio,
                id == CHAT,
            );
        }
        self.workspace.activate(id, tab);
    }
    fn command(&mut self, cmd: Command, w: &mut Window, cx: &mut Context<Self>) {
        if let Command::Close(tab) = cmd
            && let Node::Leaf(last) = self.workspace.root()
            && last.tabs() == [tab]
        {
            w.remove_window();
            return;
        }
        match cmd {
            Command::Focus(id) => self.workspace.focus(id),
            Command::Activate(tab) | Command::SelectTab(tab) => self.activate(tab),
            Command::Move(tab, boundary) => self.workspace.move_tab(tab, tab.pane(), boundary),
            Command::Close(tab) => {
                if let Node::Split { ratio, .. } = self.workspace.root() {
                    self.saved_ratio = *ratio;
                }
                self.workspace.close(tab);
            }
        }
        if let Command::Move(tab, _) = cmd
            && let Some(index) = self
                .workspace
                .root()
                .leaf(tab.pane())
                .and_then(|leaf| leaf.tabs().iter().position(|id| *id == tab))
        {
            self.strips[&tab.pane()].scroll_to_item(index);
        }
        let tab = self.workspace.current().active();
        let target = match (cmd, tab) {
            (Command::Focus(_) | Command::Activate(_), DESIGN) => self.input.focus_handle(cx),
            (Command::Focus(_) | Command::Activate(_), ROADMAP) => self.paper.clone(),
            (Command::Focus(_) | Command::Activate(_), GENERAL) => self.general.focus_handle(cx),
            (Command::Focus(_) | Command::Activate(_), tab) => self.previews[&tab].clone(),
            (Command::Move(t, _), _) => self.tabs[&t].clone(),
            _ => self.tabs[&tab].clone(),
        };
        w.focus(&target, cx);
        cx.notify()
    }
    fn offset(&self) -> f32 {
        if self.sidebar {
            t::SIDEBAR_WIDTH + t::space(16)
        } else {
            t::space(16)
        }
    }
    fn width(&self, w: &Window) -> f32 {
        (w.viewport_size().width.as_f32() - self.offset()).max(2. * MIN_PANE)
    }
    fn resize(&mut self, left: f32, w: &Window, cx: &mut Context<Self>) {
        self.workspace.resize(left, self.width(w));
        cx.notify()
    }
    fn end_resize(&mut self, event: &MouseUpEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.resizing {
            self.resizing = false;
            self.record("up", event.position, w, cx);
        }
    }
    fn nudge(&mut self, delta: f32, w: &Window, cx: &mut Context<Self>) {
        if let Some(left) = self.workspace.split(self.width(w)) {
            self.resize(left + delta, w, cx)
        }
    }
    fn scroll_document(&self, key: &str, cx: &mut Context<Self>) {
        let distance = if key.starts_with("page") {
            self.document_scroll.bounds().size.height
        } else {
            s(10)
        };
        let mut offset = self.document_scroll.offset();
        offset.y += if key.ends_with("up") {
            distance
        } else {
            -distance
        };
        self.document_scroll.set_offset(offset);
        cx.notify();
    }
    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let mods = e.keystroke.modifiers;
        let key = e.keystroke.key.as_str();
        let leaf = self.workspace.current();
        match key {
            "tab" if mods.shift => w.focus_prev(cx),
            "tab" => w.focus_next(cx),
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
            "f6" => self.command(
                Command::Focus(if leaf.id == CHAT { DRIVE } else { CHAT }),
                w,
                cx,
            ),
            "w" if mods.control || mods.platform => {
                self.command(Command::Close(leaf.active()), w, cx)
            }
            "up" | "down" | "pageup" | "pagedown" if self.paper.is_focused(w) => {
                self.scroll_document(key, cx)
            }
            "left" | "right" if self.divider.is_focused(w) => {
                self.nudge(if key == "left" { -16. } else { 16. }, w, cx)
            }
            _ => return,
        }
        match key {
            "f6" => self.record("f6", Point::default(), w, cx),
            "w" => self.record("ctrl-w", Point::default(), w, cx),
            _ => {}
        }
        cx.stop_propagation();
    }
}
