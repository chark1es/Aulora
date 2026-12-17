//! M0a desktop shell. No transport, authentication or document editing.
mod assets;
mod chat;
mod document;
mod fixture;
mod input;
mod navigation;
mod replay;
#[cfg(test)]
mod tests;
mod trace;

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
        if std::env::args().any(|s| s == "--focus-observe") {
            replay::listen(shell.clone(), window, cx);
        } else if std::env::args().any(|s| s == "--focus-replay") {
            replay::start(shell.clone(), window, cx);
        }
        shell
    }
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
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
        let tab_ids = [DESIGN, BOARD, GENERAL, NOTES, ROADMAP, GUIDE];
        let strips: HashMap<_, _> = [CHAT, DRIVE]
            .into_iter()
            .map(|p| (p, ScrollHandle::new()))
            .collect();
        let mut make_handles = || {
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
        };
        let tabs = make_handles();
        let closes = make_handles();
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
            Command::Activate(tab) | Command::SelectTab(tab) => {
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
    fn key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let mods = e.keystroke.modifiers;
        let key = e.keystroke.key.as_str();
        let leaf = self.workspace.current();
        match key {
            "tab" if mods.shift => w.focus_prev(cx),
            "tab" => w.focus_next(cx),
            "f7" if self.input.focus_handle(cx).is_focused(w)
                && std::env::args().any(|s| s == "--ime-replay") =>
            {
                self.input
                    .update(cx, |field, cx| field.record_composition(w, cx))
            }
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

    fn divider(&self, left: f32, w: &Window, cx: &mut Context<Self>) -> Control {
        let focused = self.divider.is_focused(w);
        let width = self.width(w);
        let percent = |x: f32| 100. * f64::from(x) / f64::from(width);
        let entity = cx.weak_entity();
        let mut bar = row()
            .id("divider")
            .stable("divider")
            .track_focus(&self.divider)
            .role(Role::Splitter)
            .aria_label("Resize panes")
            .aria_orientation(accesskit::Orientation::Vertical)
            .aria_numeric_value(percent(left))
            .aria_value(format!("{:.1}%", percent(left)))
            .aria_numeric_value_step(percent(16.))
            .aria_min_numeric_value(percent(MIN_PANE))
            .aria_max_numeric_value(percent(width - MIN_PANE))
            .on_a11y_action(AccessibleAction::SetValue, move |data, w, cx| {
                let value = match data {
                    Some(accesskit::ActionData::NumericValue(v)) => *v,
                    Some(accesskit::ActionData::Value(v)) => {
                        match v.trim_end_matches('%').parse() {
                            Ok(v) => v,
                            Err(_) => return,
                        }
                    }
                    _ => return,
                };
                let _ = entity.update(cx, |this, cx| {
                    this.resize(value as f32 * this.width(w) / 100., w, cx)
                });
            })
            .absolute()
            .left(px(left - 6.))
            .top_0()
            .w(s(3))
            .h_full()
            .justify_center()
            .cursor_col_resize()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, w, cx| {
                    this.resizing = true;
                    w.focus(&this.divider, cx);
                    this.record("down", event.position, w, cx);
                    cx.notify();
                }),
            )
            .group("divider")
            .child(
                div()
                    .h_full()
                    .w(px(if focused { 4. } else { 2. }))
                    .bg(c(t::ACCENT)),
            )
            .when(!focused, |x| {
                x.child(
                    div()
                        .absolute()
                        .w(s(1))
                        .h(s(10))
                        .rounded_full()
                        .group_hover("divider", |x| x.bg(c(t::ACCENT_TEXT))),
                )
            });
        for (action, delta) in [
            (AccessibleAction::Increment, 16.),
            (AccessibleAction::Decrement, -16.),
        ] {
            let entity = cx.weak_entity();
            bar = bar.on_a11y_action(action, move |_, w, cx| {
                let _ = entity.update(cx, |this, cx| this.nudge(delta, w, cx));
            });
        }
        bar
    }
    fn pane(&self, id: Pane, width: f32, w: &Window, cx: &Context<Self>) -> Control {
        let leaf = self.workspace.root().leaf(id).unwrap();
        let tab = leaf.active();
        col()
            .id(("pane", id.0 as usize))
            .track_focus(&self.panes[&id])
            .w(px(width))
            .h_full()
            .flex_none()
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.workspace.focus(id);
                    cx.notify()
                }),
            )
            .child(self.strip(leaf, w, cx))
            .child(match tab {
                DESIGN => self.chat(w, cx),
                ROADMAP => self.document(cx),
                GENERAL => col()
                    .flex_1()
                    .p_5()
                    .child(channel_title("heading.general", "general"))
                    .child(spacer())
                    .child(
                        div()
                            .p_3()
                            .mb_4()
                            .rounded_lg()
                            .bg(c(t::SURFACE_2))
                            .when(self.general.focus_handle(cx).is_focused(w), |x| {
                                x.shadow(ring())
                            })
                            .child(self.general.clone()),
                    ),
                _ => col().flex_1().p_3().child(
                    col()
                        .id("preview")
                        .stable(format!("preview.{}", tab.0))
                        .track_focus(&self.previews[&tab])
                        .role(Role::Article)
                        .aria_label(navigation::title(tab))
                        .focus(|x| x.shadow(ring()))
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .child(heading(navigation::title(tab)))
                        .child(
                            label("Preview unavailable in this shell").text_color(c(t::TEXT_MUTED)),
                        ),
                ),
            })
    }
}

impl Render for Shell {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let start = self.trace.as_ref().map(|_| std::time::Instant::now());
        let width = self.width(w);
        let sample = self.trace.as_mut().and_then(|trace| {
            trace.tick(
                start.unwrap(),
                &mut self.workspace,
                &self.timeline,
                width,
                w,
            )
        });
        if let Some(trace) = &self.trace
            && trace.calibration
        {
            return div()
                .size_full()
                .font_family(t::BODY)
                .bg(white())
                .text_color(black())
                .text_size(px(80.))
                .child(format!("Frame {}", trace.number()))
                .when_some(sample, |x, sample| {
                    x.child(
                        canvas(|_, _, _| (), move |_, _, _, _| sample.finish())
                            .absolute()
                            .size(px(1.)),
                    )
                })
                .into_any_element();
        }
        let split = self.workspace.split(width);
        let mut body = row().relative().flex_1().min_w_0().h_full();
        if let Some(left) = split {
            body = body
                .child(self.pane(CHAT, left, w, cx))
                .child(self.pane(DRIVE, width - left, w, cx))
                .child(self.divider(left, w, cx));
        } else if let Node::Leaf(leaf) = self.workspace.root() {
            body = body.child(self.pane(leaf.id, width, w, cx))
        }
        col()
            .id("aulora")
            .role(Role::Application)
            .aria_label("Aulora")
            .size_full()
            .bg(c(t::BG))
            .text_color(c(t::TEXT))
            .font_family(t::BODY)
            .text_size(fs(FontSize::Ui))
            .line_height(px(20.))
            .on_key_down(cx.listener(Self::key))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, w, cx| {
                if this.resizing && e.dragging() {
                    this.resize(e.position.x.as_f32() - this.offset(), w, cx);
                    this.record("move", e.position, w, cx);
                } else if this.observer.is_some() && e.pressed_button.is_none() {
                    this.record("probe", e.position, w, cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::end_resize))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::end_resize))
            .child(self.chrome(cx))
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .child(self.rail())
                    .when(self.sidebar, |x| x.child(self.sidebar(cx)))
                    .child(body),
            )
            .children(resize_edges())
            .when_some(sample, |x, sample| {
                x.child(
                    canvas(|_, _, _| (), move |_, _, _, _| sample.finish())
                        .absolute()
                        .size(px(1.)),
                )
            })
            .into_any_element()
    }
}

// Client decorations on Linux leave initiation of native resize gestures to the client.
fn resize_edges() -> impl IntoIterator<Item = Div> {
    use ResizeEdge::*;
    [
        Top,
        Bottom,
        Left,
        Right,
        TopLeft,
        TopRight,
        BottomLeft,
        BottomRight,
    ]
    .map(|edge| {
        let horizontal = matches!(edge, Top | Bottom);
        let vertical = matches!(edge, Left | Right);
        div()
            .absolute()
            .size(s(1))
            .when(horizontal, |x| x.w_full().cursor_row_resize())
            .when(vertical, |x| x.h_full().cursor_col_resize())
            .when(matches!(edge, Top | TopLeft | TopRight), |x| x.top_0())
            .when(matches!(edge, Bottom | BottomLeft | BottomRight), |x| {
                x.bottom_0()
            })
            .when(matches!(edge, Left | TopLeft | BottomLeft), |x| x.left_0())
            .when(matches!(edge, Right | TopRight | BottomRight), |x| {
                x.right_0()
            })
            .occlude()
            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                cx.stop_propagation();
                w.start_window_resize(edge)
            })
    })
}
