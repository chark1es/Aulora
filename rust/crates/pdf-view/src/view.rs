//! What someone sees of a PDF: its pages in one long column, and the buttons over it.

use std::ops::Range;

use aulora_api::files::PageSource;
use aulora_client_files::pages::{Column, MISSING};
use aulora_feature::Access;
use aulora_ui_gpui::{
    features::Host,
    kit::{self, Kind},
};
use gpui::{
    AnyElement, App, ClipboardItem, Context, Div, Entity, FocusHandle, Focusable, KeyDownEvent,
    Modifiers, ObjectFit, Pixels, Render, Role, ScrollHandle, SharedString, Size, Stateful,
    Subscription, Window, div, img, point, prelude::*, px,
};

use crate::pages::{Pages, State};

/// Between two pages, and around all of them.
const GAP: f32 = 16.;
const EDGE: f32 = 24.;
/// A page that fits isn't wider than this. Lines would be too long to read.
const MOST: f32 = 1_000.;
/// 1 fits into the window.
const ZOOMS: [f32; 8] = [0.5, 0.75, 1., 1.25, 1.5, 2., 3., 4.];
/// How far an arrow key goes.
const STEP: f32 = 60.;

const UNREADABLE: &str = "This page can’t be read.";
const UNLOADED: &str = "This page couldn’t be loaded.";
const EMPTY: &str = "This PDF has no pages.";

/// One PDF. Drop it when access to its place ends.
pub struct PdfView {
    pages: Entity<Pages>,
    host: Host,
    /// For the IDs of what is in it.
    id: SharedString,
    name: SharedString,
    scroll: ScrollHandle,
    /// The room in the last frame.
    room: Size<Pixels>,
    zoom: f32,
    focus: FocusHandle,
    _follows: Subscription,
}

/// Where everything is, in the points of the window.
#[derive(Clone, Debug, PartialEq)]
struct Layout {
    /// Of a page, and of the whole column.
    width: f32,
    across: f32,
    down: f32,
    view: Range<usize>,
    /// Where the first page in view begins.
    start: f32,
}

fn layout(column: &Column, room: (f32, f32), top: f32, zoom: f32) -> Layout {
    let width = (room.0 - 2. * EDGE).clamp(80., MOST) * zoom;
    let seen = (top - EDGE, top - EDGE + room.1);
    let (view, start) = column.visible(seen, width, GAP);
    let count = column.len();
    let gap_after_the_last = if count > 0 { GAP } else { 0. };
    Layout {
        width,
        across: (width + 2. * EDGE).max(room.0),
        down: column.top(count, width, GAP) - gap_after_the_last + 2. * EDGE,
        view,
        start: start + EDGE,
    }
}

/// The page that somebody reads: the one at a third of the window, or the next one below that.
fn current(column: &Column, room: (f32, f32), top: f32, zoom: f32) -> usize {
    let width = layout(column, room, top, zoom).width;
    let line = top + room.1 / 3. - EDGE;
    let mut end = 0.;
    for page in 0..column.len() {
        end += column.height(page, width);
        if end >= line {
            return page;
        }
        end += GAP;
    }
    column.len().saturating_sub(1)
}

/// The next larger or smaller step.
fn zoomed(now: f32, larger: bool) -> f32 {
    let mut steps = ZOOMS.into_iter();
    if larger {
        steps.find(|step| *step > now).unwrap_or(now)
    } else {
        steps.rev().find(|step| *step < now).unwrap_or(now)
    }
}

impl PdfView {
    pub fn new(
        host: Host,
        access: Access,
        of: PageSource,
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> Self {
        let pages = cx.new(|cx| Pages::new(access, of, cx));
        let follows = cx.observe(&pages, |_, _, cx| cx.notify());
        Self {
            pages,
            host,
            id: id.into(),
            name: name.into(),
            scroll: ScrollHandle::new(),
            room: Size::default(),
            zoom: 1.,
            focus: cx.focus_handle().tab_stop(true),
            _follows: follows,
        }
    }

    fn id(&self, name: &str) -> SharedString {
        self.host.control_id(&format!("pdf.{name}.{}", self.id))
    }

    fn space(&self) -> (f32, f32) {
        (self.room.width.as_f32(), self.room.height.as_f32())
    }

    fn top(&self) -> f32 {
        -self.scroll.offset().y.as_f32()
    }

    /// Goes so far down, or to an end.
    fn go(&self, top: f32, cx: &mut Context<Self>) {
        let pages = self.pages.read(cx);
        let Some(column) = pages.column() else { return };
        let all = layout(column, self.space(), 0., self.zoom).down;
        let most = (all - self.space().1).max(0.);
        let across = self.scroll.offset().x;
        self.scroll
            .set_offset(point(across, px(-top.clamp(0., most))));
        cx.notify();
    }

    fn page(&self, cx: &App) -> usize {
        let column = self.pages.read(cx).column();
        column.map_or(0, |column| {
            current(column, self.space(), self.top(), self.zoom)
        })
    }

    fn go_to(&self, page: usize, cx: &mut Context<Self>) {
        let width = |column: &Column| layout(column, self.space(), 0., self.zoom).width;
        let column = self.pages.read(cx).column();
        if let Some(top) = column.map(|column| column.top(page, width(column), GAP)) {
            self.go(top + EDGE / 2., cx);
        }
    }

    fn turn(&self, on: bool, cx: &mut Context<Self>) {
        let page = self.page(cx);
        let next = if on { page + 1 } else { page.saturating_sub(1) };
        self.go_to(next, cx);
    }

    /// Makes the pages larger or smaller around the place that somebody reads.
    fn zoom(&mut self, to: f32, cx: &mut Context<Self>) {
        let (space, top) = (self.space(), self.top());
        let column = self.pages.read(cx).column();
        let Some(column) = column.filter(|_| (to - self.zoom).abs() > f32::EPSILON) else {
            return;
        };
        let page = current(column, space, top, self.zoom);
        let place = |zoom: f32| {
            let width = layout(column, space, 0., zoom).width;
            let start = column.top(page, width, GAP) + EDGE;
            (start, column.height(page, width).max(1.))
        };
        let line = space.1 / 3.;
        let (old, new) = (place(self.zoom), place(to));
        let part = (top + line - old.0) / old.1;
        self.zoom = to;
        self.go(new.0 + part * new.1 - line, cx);
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        // macOS reports the arrow keys with the function modifier, and `+` can need Shift.
        let modifiers = Modifiers {
            function: false,
            shift: false,
            ..stroke.modifiers
        };
        if modifiers != Modifiers::default() {
            return;
        }
        let (top, high) = (self.top(), self.space().1);
        // A line of the last screen stays in view.
        let screen = (high - STEP).max(STEP);
        match stroke.key.as_str() {
            // It presses a button that has the keyboard.
            "space" if !self.focus.is_focused(w) => return,
            "up" => self.go(top - STEP, cx),
            "down" => self.go(top + STEP, cx),
            "pageup" => self.go(top - screen, cx),
            "space" if stroke.modifiers.shift => self.go(top - screen, cx),
            "pagedown" | "space" => self.go(top + screen, cx),
            "home" => self.go(0., cx),
            "end" => self.go(f32::MAX, cx),
            "left" => self.turn(false, cx),
            "right" => self.turn(true, cx),
            "+" | "=" => self.zoom(zoomed(self.zoom, true), cx),
            "-" => self.zoom(zoomed(self.zoom, false), cx),
            "0" => self.zoom(1., cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    /// After each frame: what is in view now, and as sharp as this screen can show it.
    fn look(&mut self, w: &Window, cx: &mut Context<Self>) {
        let room = self.scroll.bounds().size;
        if room != self.room {
            self.room = room;
            cx.notify();
        }
        let column = self.pages.read(cx).column();
        if room.width <= px(0.) {
            return;
        }
        let Some(at) = column.map(|column| layout(column, self.space(), self.top(), self.zoom))
        else {
            return;
        };
        let sharp = (at.width * w.scale_factor()).ceil() as u32;
        self.pages
            .update(cx, |pages, cx| pages.look(at.view, sharp, cx));
    }

    fn sheet(&self, page: usize, at: &Layout, top: f32, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.host.colors(cx);
        let pages = self.pages.read(cx);
        let (count, high, readable) = pages.column().map_or((0, 0., false), |column| {
            let high = column.height(page, at.width);
            (column.len(), high, column.readable(page))
        });
        let sheet = pages.sheet(page);
        let picture = sheet.and_then(|sheet| sheet.picture());
        let problem = if !readable {
            Some(UNREADABLE)
        } else if sheet.is_some_and(|sheet| sheet.has_failed())
            || (pages.is_stuck() && picture.is_none())
        {
            Some(UNLOADED)
        } else {
            None
        };
        // Whoever can't see the picture gets what is on it, or why it isn't there.
        let says = match (problem, pages.text(page)) {
            (Some(problem), None) => problem,
            (_, Some(text)) => text.text.as_str(),
            (None, None) => "Loading…",
        };
        let mut spoken = format!("Page {} of {count}. ", page + 1);
        if pages.text(page).is_some_and(|text| text.missing) {
            spoken += MISSING;
            spoken += " ";
        }
        spoken += says;
        div()
            .id(self.id(&format!("page.{page}")))
            .role(Role::Group)
            .aria_label(spoken)
            .absolute()
            .left(px((at.across - at.width) / 2.))
            .top(px(top))
            .w(px(at.width))
            .h(px(high))
            .bg(kit::color(colors.surface_2))
            .child(match (picture, problem) {
                (Some(picture), _) => img(picture.clone())
                    .size_full()
                    .object_fit(ObjectFit::Fill)
                    .into_any_element(),
                (None, problem) => {
                    let words = kit::text(problem.unwrap_or("Loading…"));
                    words.p_6().into_any_element()
                }
            })
    }

    fn bar(&self, cx: &Context<Self>) -> Div {
        let colors = self.host.colors(cx);
        let pages = self.pages.read(cx);
        let count = pages.column().map_or(0, Column::len);
        let page = self.page(cx);
        let text = pages.text(page);
        let words = text.map(|text| text.text.clone());
        let words = words.filter(|words| !words.trim().is_empty());
        let missing = text.is_some_and(|text| text.missing);
        let button = |id: &str, words: &'static str, enabled: bool| {
            kit::button(colors, self.id(id), words, Kind::Other, enabled)
        };
        let turn = |id: &str, words: &'static str, enabled: bool, on: bool| {
            button(id, words, enabled).when(enabled, |x| {
                x.on_click(cx.listener(move |this, _, _, cx| this.turn(on, cx)))
            })
        };
        let size = |id: &str, words: &'static str, to: f32| {
            let enabled = (to - self.zoom).abs() > f32::EPSILON;
            button(id, words, enabled).when(enabled, |x| {
                x.on_click(cx.listener(move |this, _, _, cx| this.zoom(to, cx)))
            })
        };
        let place = format!("Page {} of {count}", page + 1);
        let can_copy = words.is_some();
        let failed = pages.is_stuck() || pages.sheet(page).is_some_and(|sheet| sheet.has_failed());
        div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap_2()
            .px_6()
            .py_2()
            .child(turn("before", "Previous page", page > 0, false))
            .child(turn("next", "Next page", page + 1 < count, true))
            .child(kit::status(colors, self.id("place"), place, false).w_auto())
            .child(size("smaller", "Smaller", zoomed(self.zoom, false)))
            .child(size("larger", "Larger", zoomed(self.zoom, true)))
            .child(size("fit", "Fit", 1.))
            .child(
                button("copy", "Copy text", can_copy)
                    .aria_label("Copy the text of this page")
                    .when_some(words, |x, words| {
                        x.on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(words.clone()));
                        })
                    }),
            )
            .when(failed, |x| {
                x.child(button("again", "Try again", true).on_click(
                    cx.listener(|this, _, _, cx| this.pages.update(cx, Pages::try_again)),
                ))
            })
            .when(missing, |x| {
                x.child(kit::status(colors, self.id("missing"), MISSING, false))
            })
    }

    /// Why there are no pages, in their place.
    fn nothing(&self, words: SharedString, problem: bool, cx: &Context<Self>) -> AnyElement {
        let colors = self.host.colors(cx);
        let again = kit::button(colors, self.id("again"), "Try again", Kind::Other, true)
            .on_click(cx.listener(|this, _, _, cx| this.pages.update(cx, Pages::try_again)));
        div()
            .flex()
            .flex_col()
            .items_start()
            .gap_3()
            .p_6()
            .child(kit::status(colors, self.id("status"), words, problem))
            .when(problem, |x| x.child(again))
            .into_any_element()
    }

    fn column(&self, cx: &Context<Self>) -> AnyElement {
        let pages = self.pages.read(cx);
        let column = match (pages.state(), pages.column()) {
            (State::Failed(why), _) => return self.nothing(why.clone().into(), true, cx),
            (_, Some(column)) if column.is_empty() => return self.nothing(EMPTY.into(), false, cx),
            (State::Here, Some(column)) => column,
            _ => return self.nothing("Loading…".into(), false, cx),
        };
        let at = layout(column, self.space(), self.top(), self.zoom);
        let mut top = at.start;
        // Nobody knows how much room there is before the first frame.
        let view = if self.room.width > px(0.) {
            at.view.clone()
        } else {
            0..0
        };
        let sheets = view.map(|page| {
            let sheet = self.sheet(page, &at, top, cx);
            top += column.height(page, at.width) + GAP;
            sheet
        });
        let sheets: Vec<_> = sheets.collect();
        div()
            .id(self.id("pages"))
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_scroll()
            .track_scroll(&self.scroll)
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w(px(at.across))
                    .h(px(at.down))
                    .children(sheets),
            )
            .into_any_element()
    }
}

impl Focusable for PdfView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for PdfView {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        cx.on_next_frame(w, |this, w, cx| this.look(w, cx));
        let is_here = *self.pages.read(cx).state() == State::Here;
        let bar = is_here.then(|| self.bar(cx));
        div()
            .id(self.id("view"))
            .track_focus(&self.focus)
            .role(Role::Document)
            .aria_label(format!("PDF {}", self.name))
            .on_key_down(cx.listener(Self::key))
            .flex()
            .flex_col()
            .size_full()
            .children(bar)
            .child(self.column(cx))
    }
}

#[cfg(test)]
mod tests {
    use aulora_api::files::Pages as Sizes;
    use aulora_feature::fixtures::id;

    use super::*;

    /// Three pages as wide as high.
    fn column() -> Column {
        let of = PageSource::Attachment {
            attachment: id("f1"),
        };
        let sizes = Sizes {
            sizes: vec![(10., 10.); 3],
            url: "/v2/p".into(),
        };
        Column::new(of, sizes, 0)
    }

    #[test]
    fn a_page_fits_into_the_window_and_the_column_has_edges() {
        let at = layout(&column(), (448., 300.), 0., 1.);
        assert_eq!((at.width, at.across), (400., 448.));
        assert_eq!(at.down, 3. * 400. + 2. * GAP + 2. * EDGE);
        assert_eq!((at.view, at.start), (0..1, EDGE));
        // Wide windows don't make lines that nobody can read.
        assert_eq!(layout(&column(), (4_000., 300.), 0., 1.).width, MOST);
        let large = layout(&column(), (448., 300.), 0., 2.);
        assert_eq!((large.width, large.across), (800., 848.));
    }

    #[test]
    fn the_page_that_somebody_reads_is_the_one_in_the_upper_part() {
        let at = |top: f32| current(&column(), (448., 300.), top, 1.);
        assert_eq!((at(0.), at(300.), at(400.)), (0, 0, 1));
        assert_eq!(at(980.), 2);
        // In the space between two pages it is the next one, and below all of them the last.
        assert_eq!((at(330.), at(5_000.)), (1, 2));
    }

    #[test]
    fn sizes_go_step_by_step_and_end() {
        assert_eq!((zoomed(1., true), zoomed(1., false)), (1.25, 0.75));
        assert_eq!((zoomed(4., true), zoomed(0.5, false)), (4., 0.5));
    }
}
