//! A presentation, one slide at a time: its shapes on a canvas where someone chooses, moves,
//! resizes, turns and paints them, with the pointer or with the keyboard, and its lines below.
//! What comes of it, `aulora_client_edit::canvas` decides.
//!
//! It shows where things are and not what a slide looks like in the end: the design's own letters
//! and what is in a chart aren't told by the server.

use std::{
    cell::{Cell, OnceCell},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use aulora_api::documents::{
    Align, Content, Edits, Geometry, Image, Paint, Shape, ShapeKind, Slide, SlideParagraph,
};
use aulora_client_edit::{
    canvas::{self as rules, Grip, Look, Nudge},
    look::{Line, Look as Kinds, Spot},
};
use aulora_ui_gpui::kit::{self, Kind, Row, Walk};
use gpui::{
    AnyElement, App, BorderStyle, Bounds, ContentMask, Context, Corners, CursorStyle, Div,
    FocusHandle, FontStyle, FontWeight, Hsla, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, PathBuilder, Pixels, Point, RenderImage, Rgba, Role, ScrollHandle,
    SharedString, Stateful, StrikethroughStyle, Task, TextAlign, TextRun, UnderlineStyle, Window,
    canvas, div, fill, outline, point, prelude::*, px, size as sized,
};

use crate::{
    album::Album,
    model::Picture,
    paper::{Held, Shows},
};

type Colors = &'static aulora_tokens::Palette;

/// Room around the slide for what is taken hold of, in pixels.
const EDGE: f32 = 28.;
/// Half of a grip, and how far the one for turning stands off.
const GRIP: f32 = 5.;
const AWAY: f32 = 22.;
/// How far beside a grip or a line the pointer still means it.
const SLACK: f32 = 7.;
/// Letters that say no size, in points: those of a title, and all others.
const TITLE: f32 = 32.;
const PLAIN: f32 = 18.;
/// EMU in a point.
const POINT: f64 = 12_700.;
/// The usual room between a shape's side and its text.
const INSET: (f64, f64) = (91_440., 45_720.);
/// So long after the last key the shape stays, and is saved.
const SETTLES: Duration = Duration::from_millis(400);

const HELP: &str = "Page Up and Page Down choose a shape. The arrow keys move it, and with Control or Command they \
                    make it larger or smaller. [ and ] turn it. Shift goes in small steps. Escape lets go of it.";
const PLAINLY: &str = "This shows where everything is, and not exactly how it looks in the end. The design’s own letters \
                       aren’t shown, and the words of a turned shape stay level.";
const BOXED: &str = "A picture that is only a box with its name can’t be shown here. Open the presentation in another \
                     app to see it.";

/// Where the slide is in the window, and how many pixels its unit has.
#[derive(Clone, Copy, Debug, PartialEq)]
struct View {
    corner: Point<Pixels>,
    scale: f64,
}

impl View {
    /// As large as it fits. Nothing without any room.
    fn fit(bounds: Bounds<Pixels>, size: (i64, i64)) -> Option<Self> {
        let room = |own: Pixels| f64::from(own.as_f32() - 2. * EDGE);
        let (wide, high) = (room(bounds.size.width), room(bounds.size.height));
        if wide <= 0. || high <= 0. {
            return None;
        }
        let scale = (wide / size.0 as f64).min(high / size.1 as f64);
        let rest = |room: f64, own: i64| px(EDGE + ((room - own as f64 * scale) / 2.) as f32);
        let corner = bounds.origin + point(rest(wide, size.0), rest(high, size.1));
        Some(Self { corner, scale })
    }

    fn on_slide(&self, at: Point<Pixels>) -> (f64, f64) {
        let own = at - self.corner;
        let long = |own: Pixels| f64::from(own.as_f32()) / self.scale;
        (long(own.x), long(own.y))
    }

    fn on_screen(&self, (x, y): (f64, f64)) -> Point<Pixels> {
        self.corner + point(self.long(x), self.long(y))
    }

    fn long(&self, units: f64) -> Pixels {
        px((units * self.scale) as f32)
    }

    fn units(&self, pixels: f32) -> f64 {
        f64::from(pixels) / self.scale
    }
}

/// A shape that somebody has taken hold of, or moves with the keys. It is saved once they let go.
#[derive(Clone, Copy, Debug)]
struct Pull {
    shape: u32,
    /// Nothing while the whole is moved.
    grip: Option<Grip>,
    from: (f64, f64),
    was: Geometry,
    now: Geometry,
    /// With the pointer, and not with the keys.
    by_pointer: bool,
}

/// What a view has of the canvas.
#[derive(Default)]
pub struct Stage {
    /// The slide that is shown, counted from zero.
    pub slide: usize,
    chosen: Option<u32>,
    pull: Option<Pull>,
    view: Rc<Cell<Option<View>>>,
    focus: OnceCell<FocusHandle>,
    settles: Option<Task<()>>,
    /// Each of these is one stop for Tab: the slides, the shapes, and the two lines of buttons for
    /// a shape.
    slides: Walk,
    shapes: Walk,
    nudges: Walk,
    looks: Walk,
    /// The list of slides.
    list: ScrollHandle,
}

impl Stage {
    /// Whether somebody has moved something that isn't on its way yet.
    pub fn is_held(&self) -> bool {
        self.pull.is_some_and(|pull| pull.now != pull.was)
    }

    /// Another version is shown. The slide and the shape stay if they are still there.
    pub fn take(&mut self, content: &Content) {
        self.drop_it();
        let Content::Deck(deck) = content else { return };
        self.slide = self.slide.min(deck.slides.len().saturating_sub(1));
        let chosen = self.chosen;
        self.chosen = chosen.filter(|id| rules::shape(content, self.slide, *id).is_some());
    }

    /// The shape is where it was.
    pub fn drop_it(&mut self) {
        (self.pull, self.settles) = (None, None);
    }

    fn focus(&self, cx: &App) -> &FocusHandle {
        self.focus.get_or_init(|| cx.focus_handle().tab_stop(true))
    }
}

pub fn shade(color: &str) -> Option<Hsla> {
    let number = u32::from_str_radix(color, 16).ok()?;
    let part = |shift: u32| ((number >> shift) & 0xff) as f32 / 255.;
    let (r, g, b) = (part(16), part(8), part(0));
    Some(Rgba { r, g, b, a: 1. }.into())
}

const WHITE: Hsla = Hsla {
    h: 0.,
    s: 0.,
    l: 1.,
    a: 1.,
};
const INK: Hsla = Hsla {
    h: 0.,
    s: 0.,
    l: 0.13,
    a: 1.,
};

/// Black or white if the letters could hardly be read on what is behind them: a file can count
/// on a background that isn't shown here.
///
/// Nobody knows what a picture looks like behind them, so there they keep their own colour.
pub fn legible(own: Option<Hsla>, behind: Option<Hsla>) -> Hsla {
    let Some(behind) = behind else {
        return own.unwrap_or(INK);
    };
    let plain = if behind.l > 0.5 { INK } else { WHITE };
    own.filter(|own| (own.l - behind.l).abs() > 0.25)
        .unwrap_or(plain)
}

/// A button with a colour on it, as a full square or as a ring.
pub fn swatch(colors: Colors, id: SharedString, look: &Look, is_ring: bool) -> Stateful<Div> {
    let color = look.color.and_then(shade);
    let inside = div()
        .size(kit::space(5))
        .rounded(kit::space(1))
        .border_color(color.unwrap_or(kit::color(colors.control).into()))
        .map(|x| match (is_ring, color) {
            (true, _) => x.border_3(),
            (false, Some(color)) => x.border_1().bg(color),
            (false, None) => x.border_1(),
        })
        .flex()
        .items_center()
        .justify_center()
        .when(color.is_none(), |x| x.child("×"));
    kit::frame(colors, id, look.words.clone())
        .size(kit::space(9))
        .when(look.on, |x| x.border_color(kit::color(colors.focus)))
        .child(inside)
}

/// A picture that fills a shape or the slide, and what is cut off at its four sides.
#[derive(Clone)]
struct Filled {
    picture: Arc<RenderImage>,
    crop: [f64; 4],
}

/// The picture, if it is here.
fn filled(image: Option<&Image>, album: Option<&Album>) -> Option<Filled> {
    let image = image?;
    let Picture::Here(picture) = album?.picture(image)? else {
        return None;
    };
    let crop = image.crop.unwrap_or_default();
    Some(Filled {
        picture: picture.clone(),
        crop: crop.map(|side| f64::from(side) / 100_000.),
    })
}

/// Where all of a picture is, if the part that isn't cut off fills `area`. Nothing if nothing is
/// left of it.
fn uncut(area: Bounds<Pixels>, [left, top, right, bottom]: [f64; 4]) -> Option<Bounds<Pixels>> {
    let (across, down) = (1. - left - right, 1. - top - bottom);
    if across < 0.001 || down < 0.001 {
        return None;
    }
    let (wide, high) = (
        f64::from(area.size.width.as_f32()) / across,
        f64::from(area.size.height.as_f32()) / down,
    );
    Some(Bounds {
        origin: area.origin - point(px((wide * left) as f32), px((high * top) as f32)),
        size: sized(px(wide as f32), px(high as f32)),
    })
}

/// What is behind the shapes of a slide.
#[derive(Clone)]
struct Ground {
    color: Hsla,
    picture: Option<Filled>,
}

/// What is drawn of a shape.
struct Drawn {
    place: Geometry,
    kind: ShapeKind,
    /// For what isn't shown as it is, such as a picture.
    words: Option<SharedString>,
    fill: Option<Hsla>,
    picture: Option<Filled>,
    line: Option<(Hsla, f64)>,
    text: Vec<SlideParagraph>,
    size: f32,
}

fn drawn(shape: &Shape, place: Geometry, album: Option<&Album>) -> Drawn {
    let color = |paint: &Option<Paint>| match paint {
        Some(Paint::Solid { color }) => shade(color),
        _ => None,
    };
    let is_title = matches!(shape.placeholder.as_deref(), Some("title" | "ctrTitle"));
    let shows = matches!(
        shape.kind,
        ShapeKind::Shape | ShapeKind::Connector | ShapeKind::Group
    );
    let picture = filled(shape.image.as_ref(), album).filter(|_| is_level(&place));
    let is_boxed = !shows && picture.is_none();
    Drawn {
        place,
        kind: shape.kind,
        words: is_boxed.then(|| rules::name(shape).into()),
        fill: color(&shape.fill).or_else(|| shade(shape.shade.as_deref()?)),
        picture,
        line: color(&shape.line.paint).map(|color| {
            let width = shape.line.width.unwrap_or(POINT as u32);
            (color, f64::from(width))
        }),
        text: shape.paragraphs.clone(),
        size: if is_title { TITLE } else { PLAIN },
    }
}

/// The letters of a paragraph with their looks. All have the size of the largest.
fn runs(own: &SlideParagraph, usual: f32, behind: Option<Hsla>, w: &Window) -> (f32, Vec<TextRun>) {
    let font = w.text_style().font();
    let run = |len: usize| TextRun {
        len,
        font: font.clone(),
        color: legible(None, behind),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let sizes = own.runs.iter().filter_map(|run| run.format.size);
    // In half points.
    let size = sizes.max().map_or(usual, |size| size as f32 / 2.);
    // Offsets count letters there and bytes here.
    let mut ends: Vec<usize> = own.text.char_indices().map(|(at, _)| at).collect();
    ends.push(own.text.len());
    let byte = |at: usize| ends[at.min(ends.len() - 1)];
    let (mut all, mut done) = (vec![], 0);
    for part in &own.runs {
        let (from, to) = (byte(part.start).max(done), byte(part.end));
        if to <= from {
            continue;
        }
        all.extend((from > done).then(|| run(from - done)));
        let (look, mut new) = (&part.format, run(to - from));
        if look.bold == Some(true) {
            new.font.weight = FontWeight::BOLD;
        }
        if look.italic == Some(true) {
            new.font.style = FontStyle::Italic;
        }
        new.color = legible(look.color.as_deref().and_then(shade), behind);
        let color = Some(new.color);
        new.underline = (look.underline == Some(true)).then(|| UnderlineStyle {
            thickness: px(1.),
            color,
            wavy: false,
        });
        new.strikethrough = (look.strike == Some(true)).then(|| StrikethroughStyle {
            thickness: px(1.),
            color,
        });
        all.push(new);
        done = to;
    }
    all.extend((done < own.text.len()).then(|| run(own.text.len() - done)));
    (size, all)
}

fn text(own: &Drawn, view: &View, ground: &Ground, w: &mut Window, cx: &mut App) {
    let below = ground.picture.is_none().then_some(ground.color);
    let behind = match own.picture {
        Some(_) => None,
        None => own.fill.or(below),
    };
    let wide = view.long((own.place.width as f64 - 2. * INSET.0).max(POINT));
    let (x, y) = (own.place.x as f64 + INSET.0, own.place.y as f64 + INSET.1);
    let mut at = view.on_screen((x, y));
    let end = view.on_screen((x, y + own.place.height as f64)).y;
    for part in &own.text {
        let (points, mut runs) = runs(part, own.size, behind, w);
        let letters = view.long(f64::from(points) * POINT);
        let high = letters * 1.2;
        // Too small to be read, and slow to lay out.
        if letters < px(2.) || at.y > end {
            return;
        }
        let Some(first) = runs.first_mut() else {
            at.y += high;
            continue;
        };
        let dot = if part.list.is_some() { "• " } else { "" };
        first.len += dot.len();
        let words = format!("{dot}{}", part.text);
        let align = match part.align {
            Some(Align::Center) => TextAlign::Center,
            Some(Align::Right) => TextAlign::Right,
            _ => TextAlign::Left,
        };
        let level = view.long(f64::from(part.level) * 2. * f64::from(points) * POINT);
        let origin = point(at.x + level, at.y);
        let room = (wide - level).max(px(8.));
        let lines = w
            .text_system()
            .shape_text(words.into(), letters, &runs, Some(room), None);
        let Ok(lines) = lines else { return };
        let area = |y: Pixels, high: Pixels| Bounds {
            origin: point(origin.x, y),
            size: sized(room, high),
        };
        for line in lines {
            let own = line.size(high).height;
            let _ = line.paint(
                point(origin.x, at.y),
                high,
                align,
                Some(area(at.y, own)),
                w,
                cx,
            );
            at.y += own;
        }
    }
}

fn outlined(corners: &[(f64, f64); 4], view: &View, width: Pixels, color: Hsla, w: &mut Window) {
    let points = corners.map(|at| view.on_screen(at));
    let mut path = PathBuilder::stroke(width);
    path.add_polygon(&points, true);
    if let Ok(path) = path.build() {
        w.paint_path(path, color);
    }
}

/// Fills an area with a picture. One that can't be drawn leaves it as it was.
fn hang(own: &Filled, area: Bounds<Pixels>, w: &mut Window) {
    if let Some(whole) = uncut(area, own.crop) {
        let none = Corners::default();
        let _ = w.paint_image(area, whole, none, own.picture.clone(), 0, false);
    }
}

fn paint(own: &Drawn, view: &View, ground: &Ground, faint: Hsla, w: &mut Window, cx: &mut App) {
    let corners = rules::corners(&own.place);
    if own.kind == ShapeKind::Connector {
        let (color, width) = own.line.unwrap_or((INK, POINT));
        let mut path = PathBuilder::stroke(view.long(width).max(px(1.)));
        // From the upper left corner to the lower right one, unless it is flipped.
        let ends = match own.place.flip_horizontal != own.place.flip_vertical {
            true => (corners[1], corners[3]),
            false => (corners[0], corners[2]),
        };
        path.move_to(view.on_screen(ends.0));
        path.line_to(view.on_screen(ends.1));
        if let Ok(path) = path.build() {
            w.paint_path(path, color);
        }
        return;
    }
    let inside = own
        .fill
        .or_else(|| own.words.as_ref().map(|_| faint.opacity(0.35)));
    if let Some(color) = inside {
        let mut path = PathBuilder::fill();
        path.add_polygon(&corners.map(|at| view.on_screen(at)), true);
        if let Ok(path) = path.build() {
            w.paint_path(path, color);
        }
    }
    if let Some(picture) = &own.picture {
        let place = (own.place.x as f64, own.place.y as f64);
        let size = (own.place.width as f64, own.place.height as f64);
        let area = Bounds {
            origin: view.on_screen(place),
            size: sized(view.long(size.0), view.long(size.1)),
        };
        hang(picture, area, w);
    }
    match own.line {
        Some((color, width)) => {
            outlined(&corners, view, view.long(width).max(px(1.)), color, w);
        }
        // Or nobody would see where it is.
        None if own.picture.is_none() => outlined(&corners, view, px(1.), faint, w),
        None => {}
    }
    if let Some(words) = &own.words {
        let run = TextRun {
            len: words.len(),
            font: w.text_style().font(),
            color: legible(None, Some(ground.color)),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let at = view.on_screen((own.place.x as f64, own.place.y as f64));
        let line = w
            .text_system()
            .shape_line(words.clone(), kit::small(), &[run], None);
        let _ = line.paint(
            at + point(px(4.), px(2.)),
            kit::small() * 1.2,
            TextAlign::Left,
            None,
            w,
            cx,
        );
    }
    text(own, view, ground, w, cx);
}

/// What somebody can take hold of around the chosen shape.
fn grips(shape: &Shape, place: Geometry, view: &View) -> Vec<(Grip, Point<Pixels>)> {
    let shape = Shape {
        geometry: Some(place),
        ..shape.clone()
    };
    let all = rules::grips(&shape, view.units(AWAY)).into_iter();
    all.map(|(grip, at)| (grip, view.on_screen(at))).collect()
}

fn nudges() -> [(&'static str, &'static str, Nudge); 10] {
    [
        ("left", "Left", Nudge::Move(-1, 0)),
        ("right", "Right", Nudge::Move(1, 0)),
        ("up", "Up", Nudge::Move(0, -1)),
        ("down", "Down", Nudge::Move(0, 1)),
        ("narrower", "Narrower", Nudge::Grow(-1, 0)),
        ("wider", "Wider", Nudge::Grow(1, 0)),
        ("lower", "Less high", Nudge::Grow(0, -1)),
        ("higher", "Higher", Nudge::Grow(0, 1)),
        ("turn-left", "Turn left", Nudge::Turn(-1)),
        ("turn-right", "Turn right", Nudge::Turn(1)),
    ]
}

/// Whether a picture stays a box with its name, and isn't only on its way.
fn is_boxed(shape: &Shape, album: Option<&Album>) -> bool {
    let turned = shape.geometry.is_some_and(|own| !is_level(&own));
    let failed = match (album, &shape.image) {
        (Some(album), Some(image)) => matches!(album.picture(image), Some(Picture::Failed)),
        // Nobody loads any here, or the server didn't say which one it is.
        _ => true,
    };
    shape.kind == ShapeKind::Picture && (turned || failed)
}

/// Nothing here can turn a picture.
fn is_level(own: &Geometry) -> bool {
    rules::degrees(own) == 0 && !own.flip_horizontal && !own.flip_vertical
}

/// Whether a line is a text of this slide.
fn is_on(line: &Line, own: usize) -> bool {
    matches!(line.spot, Some(Spot::Slide { slide, .. }) if slide == own)
}

/// The first words on a slide, to know it again.
fn title(slide: &Slide) -> &str {
    let shapes = slide.shapes.iter().flat_map(|shape| &shape.paragraphs);
    let mut texts = shapes.map(|own| own.text.trim());
    texts.find(|text| !text.is_empty()).unwrap_or_default()
}

/// A view that shows a presentation.
pub trait Slides: Shows {
    fn show_slide(&mut self, slide: usize, cx: &mut Context<Self>) {
        self.let_go(cx);
        if self.is_busy(cx) {
            return;
        }
        let paper = self.paper_mut();
        paper.close_line();
        (paper.stage.slide, paper.stage.chosen) = (slide, None);
        self.rests(cx);
    }

    /// Shows the slide that this line is on, and brings the line into view below it.
    fn go_to_line(&mut self, line: usize, cx: &mut Context<Self>) {
        let Some(held) = &self.paper().held else {
            return;
        };
        let mut before = held.lines.iter().take(line + 1).rev();
        let slide = before.find_map(|line| match line.look {
            Kinds::Slide(number) => Some(number - 1),
            _ => None,
        });
        let Some(slide) = slide else { return };
        if self.paper().stage.slide != slide {
            self.show_slide(slide, cx);
        }
        let paper = self.paper();
        let (Some(held), Some(own)) = (&paper.held, self.slide_shown()) else {
            return;
        };
        let above = held.lines.iter().take(line);
        let above = above.filter(|line| is_on(line, slide)).count();
        // The chosen shape, the slide's heading, that of the shapes, all shapes and the note.
        let first = usize::from(self.shape_chosen().is_some()) + 3 + own.shapes.len();
        paper.scroll().scroll_to_item(first + above);
        cx.notify();
    }

    /// Nothing is held any more. A newer version can have waited for that.
    fn rests(&mut self, cx: &mut Context<Self>) {
        self.paper_mut().catch_up();
        self.caught_up(cx);
        cx.notify();
    }

    fn slide_shown(&self) -> Option<&Slide> {
        let paper = self.paper();
        rules::slide(&paper.held.as_ref()?.content, paper.stage.slide)
    }

    fn shape_chosen(&self) -> Option<&Shape> {
        let id = self.paper().stage.chosen?;
        self.slide_shown()?.shapes.iter().find(|own| own.id == id)
    }

    fn slide_size(&self) -> (i64, i64) {
        let held = self.paper().held.as_ref();
        held.map_or((1, 1), |held| rules::size(&held.content))
    }

    /// Where a shape is in words, also while somebody moves it: whoever doesn't see it hears each
    /// step.
    fn place_of(&self, shape: &Shape) -> Option<String> {
        let pull = self.paper().stage.pull;
        let pull = pull.filter(|pull| pull.shape == shape.id);
        let place = pull.map(|pull| pull.now).or(shape.geometry)?;
        Some(rules::place(&place))
    }

    fn choose(&mut self, shape: Option<u32>, cx: &mut Context<Self>) {
        self.let_go(cx);
        self.paper_mut().stage.chosen = shape;
        cx.notify();
    }

    /// Sends a step, and shows at once what comes of it.
    fn step(&mut self, edits: &Edits, cx: &mut Context<Self>) {
        match self.send(edits.clone(), cx) {
            Ok(()) => {
                if let Some(held) = &mut self.paper_mut().held {
                    rules::show(&mut held.content, edits);
                }
            }
            Err(why) => self.complain(why),
        }
        cx.notify();
    }

    /// The shape stays where it is now, and that is saved.
    fn let_go(&mut self, cx: &mut Context<Self>) {
        let stage = &mut self.paper_mut().stage;
        stage.settles = None;
        let Some(pull) = stage.pull.take() else {
            return;
        };
        let slide = stage.slide;
        let shape = self.slide_shown().and_then(|slide| {
            let mut shapes = slide.shapes.iter();
            shapes.find(|own| own.id == pull.shape)
        });
        let edits = shape.and_then(|shape| rules::put(slide, shape, pull.now));
        if let Some(edits) = edits {
            self.step(&edits, cx);
        }
        self.rests(cx);
    }

    fn press_slide(&mut self, event: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        self.let_go(cx);
        let stage = &self.paper().stage;
        let (focus, view) = (stage.focus(cx).clone(), stage.view.get());
        w.focus(&focus, cx);
        // It would take the keyboard once more, also from a line that opens now.
        w.prevent_default();
        let Some(view) = view else { return };
        if event.click_count == 2 && self.open_text(w, cx) {
            return;
        }
        let at = view.on_slide(event.position);
        let may = self.may_change(cx) && !self.is_busy(cx);
        // The grips of the chosen shape lie over everything else.
        let taken = self.shape_chosen().filter(|_| may).and_then(|shape| {
            let near = |to: Point<Pixels>| {
                let off = event.position - to;
                off.x.abs() <= px(SLACK) && off.y.abs() <= px(SLACK)
            };
            let was = shape.geometry?;
            let all = grips(shape, was, &view);
            // The last one is that for turning, which can lie over a side of a small shape.
            let (grip, _) = all.into_iter().rev().find(|(_, to)| near(*to))?;
            Some((shape.id, Some(was), Some(grip)))
        });
        let taken = taken.or_else(|| {
            let slide = self.slide_shown()?;
            let chosen = self.paper().stage.chosen;
            let id = rules::hit(slide, at, view.units(SLACK), chosen)?;
            let shape = slide.shapes.iter().find(|own| own.id == id)?;
            Some((id, shape.geometry, None))
        });
        let chosen = taken.map(|(id, ..)| id);
        self.paper_mut().stage.chosen = chosen;
        let moves = self
            .shape_chosen()
            .is_some_and(|own| may && rules::can(own).moves);
        self.paper_mut().stage.pull = taken.filter(|_| moves).and_then(|(shape, was, grip)| {
            Some(Pull {
                shape,
                grip,
                from: at,
                was: was?,
                now: was?,
                by_pointer: true,
            })
        });
        cx.notify();
    }

    fn pull_shape(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let size = self.slide_size();
        let stage = &mut self.paper_mut().stage;
        let (Some(view), Some(pull)) = (stage.view.get(), &mut stage.pull) else {
            return;
        };
        if !pull.by_pointer {
            return;
        }
        // It can have been let go outside of the window.
        if event.pressed_button != Some(MouseButton::Left) {
            return self.let_go(cx);
        }
        let at = view.on_slide(event.position);
        let fixed = event.modifiers.shift;
        pull.now = match pull.grip {
            Some(grip) => rules::pulled(&pull.was, grip, at, fixed),
            None => {
                let mut by = (at.0 - pull.from.0, at.1 - pull.from.1);
                // Straight to one side.
                if fixed && by.0.abs() > by.1.abs() {
                    by.1 = 0.;
                } else if fixed {
                    by.0 = 0.;
                }
                rules::moved(&pull.was, by, size)
            }
        };
        cx.notify();
    }

    /// One step, by a key or a button. Several in a row are saved as one.
    fn nudge(&mut self, by: Nudge, fine: bool, cx: &mut Context<Self>) {
        if !self.may_change(cx) || self.is_busy(cx) {
            return;
        }
        let size = self.slide_size();
        let Some(shape) = self.shape_chosen() else {
            return;
        };
        let Some(was) = shape.geometry else {
            return self.complain_about(cx);
        };
        let pull = self.paper().stage.pull;
        if pull.is_some_and(|pull| pull.by_pointer) {
            return;
        }
        let now = pull.filter(|pull| pull.shape == shape.id);
        let there = Shape {
            geometry: Some(now.map_or(was, |pull| pull.now)),
            ..shape.clone()
        };
        let Some(now) = rules::nudged(&there, by, fine, size) else {
            return self.complain_about(cx);
        };
        let settles = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLES).await;
            let _ = this.update(cx, |this, cx| this.let_go(cx));
        });
        let stage = &mut self.paper_mut().stage;
        stage.pull = Some(Pull {
            shape: there.id,
            grip: None,
            from: (0., 0.),
            was,
            now,
            by_pointer: false,
        });
        stage.settles = Some(settles);
        cx.notify();
    }

    /// Why the chosen shape can't do that.
    fn complain_about(&mut self, cx: &mut Context<Self>) {
        let why = self.shape_chosen().and_then(|own| rules::can(own).why);
        if let Some(why) = why {
            self.complain(why.into());
            cx.notify();
        }
    }

    /// Goes to the text of the chosen shape. False if it has none that can be changed.
    fn open_text(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.may_change(cx) || self.is_busy(cx) {
            return false;
        }
        let slide = self.paper().stage.slide;
        let first = self.shape_chosen().and_then(|own| {
            let spot = Spot::Slide {
                slide,
                text: own.text?,
                paragraph: 0,
            };
            let mut lines = self.paper().held.as_ref()?.lines.iter();
            let line = lines.find(|line| line.spot == Some(spot) && line.locked.is_none())?;
            Some((spot, line.text.clone()))
        });
        let Some((spot, words)) = first else {
            return false;
        };
        self.enter_line(spot, &words, w, cx);
        true
    }

    fn slide_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        let mods = stroke.modifiers;
        if mods.alt || mods.function {
            return;
        }
        let sizes = mods.control || mods.platform;
        let key = stroke.key.as_str();
        let stage = &self.paper().stage;
        let chosen = stage.chosen;
        match key {
            "pageup" | "pagedown" if !sizes => {
                let next = self
                    .slide_shown()
                    .and_then(|slide| rules::next(slide, chosen, key == "pageup"));
                self.choose(next, cx);
            }
            "escape" if stage.pull.is_some() => {
                self.paper_mut().stage.drop_it();
                self.rests(cx);
            }
            "escape" if chosen.is_some() => self.choose(None, cx),
            "enter" if !event.is_held && !sizes => {
                self.let_go(cx);
                if !self.open_text(w, cx) {
                    return;
                }
            }
            _ => {
                let nudge = rules::key(key, sizes).filter(|_| chosen.is_some());
                let Some(nudge) = nudge else { return };
                self.nudge(nudge, mods.shift, cx);
            }
        }
        cx.stop_propagation();
    }

    // What is drawn.

    fn drawn_deck(&self, held: &Held, w: &Window, cx: &Context<Self>) -> AnyElement {
        let Some(slide) = self.slide_shown() else {
            let colors = self.at().colors(cx);
            let words = kit::status(colors, self.part("body"), "There is no slide in it.", false);
            return div().p_6().child(words).into_any_element();
        };
        let id = self.part("document");
        div()
            .id(id.clone())
            .accessibility_id(id)
            .role(Role::Document)
            .aria_label(self.title(cx))
            .flex()
            .size_full()
            .children(self.slide_list(held, w, cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.drawn_canvas(slide, cx))
                    .child(self.below(held, slide, w, cx)),
            )
            .into_any_element()
    }

    fn slide_list(&self, held: &Held, w: &Window, cx: &Context<Self>) -> Option<Stateful<Div>> {
        let colors = self.at().colors(cx);
        let stage = &self.paper().stage;
        let shown = stage.slide;
        let Content::Deck(deck) = &held.content else {
            return None;
        };
        let rows = deck.slides.iter().enumerate().map(|(at, slide)| {
            let look = Row {
                chosen: at == shown,
                ..Row::default()
            };
            let hidden = if slide.hidden { ", hidden" } else { "" };
            let (words, title) = (format!("{}", at + 1), title(slide));
            let id = self.part(&format!("slides.{at}"));
            let begins = if title.is_empty() { "" } else { ": " };
            let spoken = format!("Slide {words}{hidden}{begins}{title}");
            kit::row(colors, id, format!("{words}  {title}"), spoken, look)
                .on_click(cx.listener(move |this, _, _, cx| this.show_slide(at, cx)))
        });
        let reveal = |at| stage.list.scroll_to_item(at);
        let rows = stage.slides.all(rows, Some(shown), reveal, w, cx);
        let list = kit::side_list(colors, self.part("slides"), "Slides")
            .track_scroll(&stage.list)
            .on_key_down(cx.listener(|this, event, w, cx| {
                this.paper().stage.slides.key(event, w, cx);
            }));
        Some(list.children(rows))
    }

    fn drawn_canvas(&self, slide: &Slide, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.at().colors(cx);
        let stage = &self.paper().stage;
        let (size, view) = (self.slide_size(), stage.view.clone());
        let pull = stage.pull;
        let places = match pull {
            Some(pull) => rules::preview(slide, pull.shape, pull.now),
            None => slide.shapes.iter().map(|own| own.geometry).collect(),
        };
        let album = self.album().map(|album| album.read(cx));
        let below = slide.background.as_ref();
        let ground = Ground {
            color: below
                .and_then(|own| shade(own.color.as_deref()?))
                .unwrap_or(WHITE),
            picture: filled(below.and_then(|own| own.image.as_ref()), album),
        };
        let all: Vec<Drawn> = slide
            .shapes
            .iter()
            .zip(&places)
            .filter_map(|(shape, place)| Some(drawn(shape, (*place)?, album)))
            .collect();
        let chosen = self.shape_chosen().and_then(|shape| {
            let at = slide.shapes.iter().position(|own| own.id == shape.id)?;
            Some((shape.clone(), places[at]?))
        });
        let may = self.may_change(cx);
        let [faint, strong, border] =
            [colors.rule, colors.focus, colors.border].map(|color| Hsla::from(kit::color(color)));
        let picture = canvas(
            move |bounds, _, _| {
                #[cfg(feature = "fixtures")]
                crate::fixtures::drawn(bounds);
                let own = View::fit(bounds, size);
                view.set(own);
                own
            },
            move |bounds, own, w, cx| {
                let Some(view) = own else { return };
                let sheet = Bounds {
                    origin: view.corner,
                    size: sized(view.long(size.0 as f64), view.long(size.1 as f64)),
                };
                w.with_content_mask(Some(ContentMask { bounds }), |w| {
                    w.paint_quad(fill(sheet, ground.color));
                    if let Some(picture) = &ground.picture {
                        hang(picture, sheet, w);
                    }
                    for own in &all {
                        paint(own, &view, &ground, faint, w, cx);
                    }
                    w.paint_quad(outline(sheet, border, BorderStyle::Solid));
                    let Some((shape, place)) = &chosen else {
                        return;
                    };
                    outlined(&rules::corners(place), &view, px(2.), strong, w);
                    for (grip, at) in grips(shape, *place, &view).into_iter().filter(|_| may) {
                        let half = px(GRIP);
                        let area = Bounds {
                            origin: at - point(half, half),
                            size: sized(half * 2., half * 2.),
                        };
                        let inside = if grip == Grip::Turn { strong } else { WHITE };
                        w.paint_quad(fill(area, inside));
                        w.paint_quad(outline(area, strong, BorderStyle::Solid));
                    }
                });
            },
        )
        .size_full();
        let id = self.part("canvas");
        let count = slide.shapes.len();
        let words = format!(
            "Slide {} with {count} {}",
            stage.slide + 1,
            if count == 1 { "shape" } else { "shapes" }
        );
        let pulls = pull.is_some_and(|pull| pull.by_pointer);
        div()
            .id(id.clone())
            .accessibility_id(id)
            .debug_selector(|| "slide-canvas".into())
            .role(Role::Group)
            .aria_label(words)
            .aria_description(HELP)
            .track_focus(stage.focus(cx))
            .flex_1()
            .min_h(kit::space(50))
            .border_2()
            .border_color(gpui::transparent_black())
            .focus_visible(|x| x.border_color(kit::color(colors.focus)))
            .when(pulls, |x| x.cursor(CursorStyle::ClosedHand))
            .on_key_down(cx.listener(Self::slide_key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press_slide))
            .on_mouse_move(cx.listener(|this, event, _, cx| this.pull_shape(event, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.let_go(cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.paper().stage.pull.is_some_and(|pull| pull.by_pointer) {
                        this.let_go(cx);
                    }
                }),
            )
            .child(picture)
    }

    /// What can be done with the slide and the chosen shape, a list of all shapes for whoever
    /// uses no pointer, and the slide's lines.
    fn below(&self, held: &Held, slide: &Slide, w: &Window, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.at().colors(cx);
        let (at, may) = (self.paper().stage.slide, self.may_change(cx));
        let lines = held.lines.iter().enumerate();
        let lines = lines.filter(|(_, line)| is_on(line, at));
        let lines: Vec<_> = lines
            .map(|(row, line)| self.drawn_line(row, line, may, w, cx))
            .collect();
        let head = held
            .lines
            .iter()
            .find(|line| line.look == Kinds::Slide(at + 1));
        let head = head.map(|line| match may {
            true => self.drawn_slide(at, &line.text, cx),
            false => kit::section(self.part("slide.head"), line.text.clone()).into_any_element(),
        });
        let chosen = self.shape_chosen();
        let rows = slide.shapes.iter().enumerate().map(|(row, shape)| {
            let look = Row {
                chosen: chosen.is_some_and(|own| own.id == shape.id),
                ..Row::default()
            };
            let (id, name) = (shape.id, rules::name(shape));
            let spoken = match self.place_of(shape) {
                Some(place) => format!("{name}. {place}"),
                None => name.clone(),
            };
            let own = self.part(&format!("shape.{row}"));
            kit::row(colors, own, name, spoken, look).on_click(cx.listener(
                move |this, _, w, cx| {
                    this.choose(Some(id), cx);
                    let focus = this.paper().stage.focus(cx).clone();
                    w.focus(&focus, cx);
                },
            ))
        });
        let place = chosen.and_then(|own| slide.shapes.iter().position(|shape| shape.id == own.id));
        let scroll = self.paper().scroll();
        // Behind what is said of the chosen one, the slide's own line and the heading.
        let front = usize::from(chosen.is_some()) + usize::from(head.is_some()) + 1;
        let reveal = |at| scroll.scroll_to_item(front + at);
        let stage = &self.paper().stage;
        let rows = stage.shapes.all(rows, place, reveal, w, cx);
        let album = self.album().map(|album| album.read(cx));
        let note = match slide.shapes.iter().any(|shape| is_boxed(shape, album)) {
            true => format!("{PLAINLY} {BOXED}"),
            false => PLAINLY.to_owned(),
        };
        let id = self.part("slide");
        div()
            .id(id)
            .track_scroll(scroll)
            .on_key_down(cx.listener(|this, event, w, cx| {
                this.paper().stage.shapes.key(event, w, cx);
            }))
            .flex_none()
            .h(gpui::relative(0.45))
            .overflow_y_scroll()
            .border_t_1()
            .border_color(kit::color(colors.border))
            .p_4()
            .children(chosen.map(|shape| self.about(shape, may, w, cx)))
            .children(head)
            .child(kit::section(
                self.part("shapes"),
                "Shapes, from back to front",
            ))
            .children(rows)
            .child(kit::note(colors, self.part("shapes.note"), note))
            .children(lines)
    }

    /// The chosen shape: where it is, and what can be done with it.
    fn about(&self, shape: &Shape, may: bool, w: &Window, cx: &Context<Self>) -> Div {
        let colors = self.at().colors(cx);
        let can = rules::can(shape);
        let words = [Some(rules::name(shape)), self.place_of(shape)]
            .into_iter()
            .flatten();
        let words = words.collect::<Vec<_>>().join(". ");
        let steps = nudges().into_iter().filter(|(_, _, by)| match by {
            Nudge::Move(..) => can.moves,
            Nudge::Grow(..) => can.sizes,
            Nudge::Turn(_) => can.turns,
        });
        let steps: Vec<_> = steps
            .filter(|_| may)
            .map(|(key, words, by)| {
                self.press(
                    &format!("nudge.{key}"),
                    words,
                    true,
                    cx,
                    move |this, _, cx| {
                        this.nudge(by, false, cx);
                    },
                )
            })
            .collect();
        let looks: Vec<_> = rules::looks(self.paper().stage.slide, shape)
            .into_iter()
            .filter(|_| may)
            .map(|look| self.drawn_look(look, cx))
            .collect();
        let stage = &self.paper().stage;
        let steps = stage.nudges.all(steps, None, |_| {}, w, cx);
        let looks = stage.looks.all(looks, None, |_| {}, w, cx);
        let line = |name: &str, words: &'static str, all: Vec<Stateful<Div>>| {
            let id = self.part(name);
            let line = div().id(id.clone()).accessibility_id(id);
            let line = line.role(Role::Toolbar).aria_label(words);
            line.flex().flex_wrap().gap_1().py_1().children(all)
        };
        let nudges = cx.listener(|this, event: &KeyDownEvent, w, cx| {
            this.paper().stage.nudges.key(event, w, cx);
        });
        let paints = cx.listener(|this, event: &KeyDownEvent, w, cx| {
            this.paper().stage.looks.key(event, w, cx);
        });
        div()
            .w_full()
            .pb_3()
            .child(kit::status(colors, self.part("chosen"), words, false))
            .children(
                can.why
                    .filter(|_| may)
                    .map(|why| kit::note(colors, self.part("chosen.why"), why)),
            )
            .when(may, |x| {
                x.child(line("nudges", "Place and size", steps).on_key_down(nudges))
                    .child(line("looks", "Fill and line", looks).on_key_down(paints))
            })
    }

    /// A colour as a small square, or words for how thick a line is.
    fn drawn_look(&self, look: Look, cx: &Context<Self>) -> Stateful<Div> {
        let colors = self.at().colors(cx);
        let id = self.part(&format!("look.{}", look.key));
        let button = if look.key.starts_with("width.") {
            let kind = if look.on { Kind::Main } else { Kind::Other };
            kit::button(colors, id, look.words, kind, true)
        } else {
            let is_line = look.key.starts_with("line.");
            swatch(colors, id, &look, is_line)
        };
        let edits = look.edits;
        button
            .aria_selected(look.on)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.let_go(cx);
                if !this.is_busy(cx) {
                    this.step(&edits, cx);
                }
            }))
    }
}

impl<T: Shows> Slides for T {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slide_fits_into_its_room_and_the_pointer_finds_it_again() {
        let bounds = |wide: f32, high: f32| Bounds {
            origin: point(px(10.), px(20.)),
            size: sized(px(wide), px(high)),
        };
        let size = (9_144_000, 5_143_500);
        for (wide, high) in [(900., 300.), (300., 900.), (57., 57.)] {
            let view = View::fit(bounds(wide, high), size).unwrap();
            let first = view.on_screen((0., 0.));
            let last = view.on_screen((size.0 as f64, size.1 as f64));
            assert!(first.x >= px(10. + EDGE - 0.1) && first.y >= px(20. + EDGE - 0.1));
            assert!(last.x <= px(10. + wide - EDGE + 0.1));
            assert!(last.y <= px(20. + high - EDGE + 0.1));
            let (x, y) = view.on_slide(view.on_screen((4_000_000., 1_000_000.)));
            assert!((x - 4_000_000.).abs() < 2. / view.scale);
            assert!((y - 1_000_000.).abs() < 2. / view.scale);
        }
        assert_eq!(View::fit(bounds(56., 400.), size), None);
    }

    /// What the plan asks of the canvas: 100 of 100 shapes within 2 pixels at 100% zoom.
    #[test]
    fn a_hundred_shapes_are_where_the_file_says() {
        // EMU in a pixel, at 96 to the inch.
        const PIXEL: i64 = 9_525;
        let size = (960 * PIXEL, 720 * PIXEL);
        let bounds = Bounds {
            origin: point(px(300.), px(40.)),
            size: sized(px(960. + 2. * EDGE), px(720. + 2. * EDGE)),
        };
        let view = View::fit(bounds, size).unwrap();
        for at in 0..100_i64 {
            let place = Geometry {
                x: (at % 10) * 91 * PIXEL + at * 7,
                y: (at / 10) * 68 * PIXEL + at * 11,
                width: (20 + at % 50) * PIXEL,
                height: (15 + at % 40) * PIXEL,
                ..Geometry::default()
            };
            let ends = (place.x + place.width, place.y + place.height);
            let wanted = [(place.x, place.y), ends].map(|(x, y)| {
                let pixels = |own: i64| (own as f64 / PIXEL as f64) as f32 + EDGE;
                bounds.origin + point(px(pixels(x)), px(pixels(y)))
            });
            let corners = rules::corners(&place);
            for (corner, wanted) in [corners[0], corners[2]].into_iter().zip(wanted) {
                let off = view.on_screen(corner) - wanted;
                assert!(
                    off.x.abs() < px(0.5) && off.y.abs() < px(0.5),
                    "{at}: {off:?}"
                );
            }
        }
    }

    #[test]
    fn what_is_cut_off_a_picture_lies_beside_its_shape() {
        let area = Bounds {
            origin: point(px(100.), px(50.)),
            size: sized(px(200.), px(100.)),
        };
        assert_eq!(uncut(area, [0.; 4]), Some(area));
        // The left half is cut off, and there is room below.
        let whole = uncut(area, [0.5, 0., 0., -1.]).unwrap();
        assert_eq!(whole.origin, point(px(-100.), px(50.)));
        assert_eq!(whole.size, sized(px(400.), px(50.)));
        assert_eq!(uncut(area, [0.5, 0., 0.5, 0.]), None);
        assert_eq!(uncut(area, [2., 0., 0., 0.]), None);
    }

    #[test]
    fn letters_can_always_be_read() {
        let dark = shade("202124").unwrap();
        assert_eq!(legible(Some(WHITE), Some(WHITE)), INK);
        assert_eq!(legible(Some(WHITE), Some(dark)), WHITE);
        assert_eq!(legible(None, Some(dark)), WHITE);
        let blue = shade("1a73e8").unwrap();
        assert_eq!(legible(Some(blue), Some(WHITE)), blue);
        // Over a picture.
        assert_eq!(
            (legible(Some(WHITE), None), legible(None, None)),
            (WHITE, INK)
        );
        assert_eq!(shade("no colour"), None);
    }
}
