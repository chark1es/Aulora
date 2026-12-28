//! The shapes of a slide: which one is where somebody points, how it moves, grows and turns by
//! the pointer or the keyboard, how it is painted, and which step that is. All places are in the
//! slide's own unit, of which a centimetre has 360,000. Nothing here draws.

use aulora_api::documents::{
    Content, Edits, Geometry, Line, Paint, Shape, ShapeKind, Slide, SlideEdit,
};

pub const CENTIMETRE: i64 = 360_000;
const POINT: i64 = 12_700;
/// A whole turn.
const TURN: i64 = 21_600_000;
const DEGREE: i64 = 60_000;
/// No side gets shorter than this, or nobody could take hold of it again.
const LEAST: i64 = 4 * POINT;
/// So much of a shape stays on the slide, for the same reason.
const STAYS: i64 = CENTIMETRE / 2;
/// How far one press of a key goes, and how far a fine one does.
const STEP: i64 = CENTIMETRE / 4;
const FINE: i64 = POINT;

/// What can be done with a shape, and why not the rest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Can {
    pub moves: bool,
    pub sizes: bool,
    pub turns: bool,
    pub fills: bool,
    pub lines: bool,
    pub why: Option<&'static str>,
}

const GROUPED: &str = "It is part of a group, which moves as a whole.";
const TABLE: &str = "A table is as large as its rows and columns, and can’t be turned.";
const FRAME: &str = "A chart or a diagram can’t be turned or painted here.";
const SLANTED: &str = "It is slanted or its place isn’t known, so it can’t be moved here.";

pub fn can(shape: &Shape) -> Can {
    let kind = shape.kind;
    let paints = Can {
        fills: kind == ShapeKind::Shape,
        lines: matches!(
            kind,
            ShapeKind::Shape | ShapeKind::Picture | ShapeKind::Connector
        ),
        ..Can::default()
    };
    if shape.geometry.is_none() {
        let why = Some(SLANTED);
        return Can { why, ..paints };
    }
    if shape.grouped {
        let why = Some(GROUPED);
        return Can { why, ..paints };
    }
    let framed = matches!(kind, ShapeKind::Table | ShapeKind::Frame);
    Can {
        moves: true,
        sizes: kind != ShapeKind::Table,
        turns: !framed,
        why: match kind {
            ShapeKind::Table => Some(TABLE),
            ShapeKind::Frame => Some(FRAME),
            _ => None,
        },
        ..paints
    }
}

pub fn slide(content: &Content, slide: usize) -> Option<&Slide> {
    match content {
        Content::Deck(deck) => deck.slides.get(slide),
        _ => None,
    }
}

pub fn shape(content: &Content, at: usize, id: u32) -> Option<&Shape> {
    let mut shapes = slide(content, at)?.shapes.iter();
    shapes.find(|shape| shape.id == id)
}

/// How wide and how high the slides are. Never nothing, so that it can be divided by.
pub fn size(content: &Content) -> (i64, i64) {
    match content {
        Content::Deck(deck) => (deck.width.max(1), deck.height.max(1)),
        _ => (1, 1),
    }
}

// --- In words ---

fn kind(shape: &Shape) -> &'static str {
    match shape.placeholder.as_deref() {
        Some("title" | "ctrTitle") => return "Title",
        Some("subTitle") => return "Subtitle",
        Some("sldNum") => return "Slide number",
        Some("dt") => return "Date",
        Some("ftr") => return "Footer",
        _ => {}
    }
    match shape.kind {
        ShapeKind::Shape if shape.text.is_some() => "Text",
        ShapeKind::Shape => "Shape",
        ShapeKind::Picture => "Picture",
        ShapeKind::Connector => "Line",
        ShapeKind::Table => "Table",
        ShapeKind::Frame => "Chart or diagram",
        ShapeKind::Group => "Group",
    }
}

/// What it is and how it begins, such as `Title: Harbour plan`.
pub fn name(shape: &Shape) -> String {
    const LETTERS: usize = 40;
    let mut texts = shape.paragraphs.iter().map(|own| own.text.trim());
    let text = texts.find(|text| !text.is_empty());
    let text = text.unwrap_or(shape.name.trim());
    // A break in the text is none in its name.
    let letters = text.chars().map(|x| if x.is_control() { ' ' } else { x });
    let mut short: String = letters.take(LETTERS).collect();
    if short.len() < text.len() {
        short.push('…');
    }
    match short.is_empty() {
        true => kind(shape).to_owned(),
        false => format!("{}: {short}", kind(shape)),
    }
}

/// In centimetres, with one digit behind the point if it needs that.
fn centimetres(length: i64) -> String {
    let tenths = (length as f64 * 10. / CENTIMETRE as f64).round() / 10.;
    // A nought with a sign would be read aloud.
    (tenths + 0.).to_string()
}

/// Degrees to the right, from 0 to 359.
pub fn degrees(geometry: &Geometry) -> i64 {
    ((geometry.rotation.rem_euclid(TURN) + DEGREE / 2) / DEGREE) % 360
}

/// Where it is and how large, for whoever doesn't see it.
pub fn place(geometry: &Geometry) -> String {
    let own = [geometry.x, geometry.y, geometry.width, geometry.height].map(centimetres);
    let [x, y, width, height] = own;
    let turned = match degrees(geometry) {
        0 => String::new(),
        turn => format!(", turned by {turn}°"),
    };
    format!("{x} cm from the left, {y} cm from the top, {width} by {height} cm{turned}")
}

// --- Under the pointer ---

fn middle(own: &Geometry) -> (f64, f64) {
    let at = |from: i64, size: i64| from as f64 + size as f64 / 2.;
    (at(own.x, own.width), at(own.y, own.height))
}

/// A place on the slide after a turn around nought.
fn around((x, y): (f64, f64), rotation: i64) -> (f64, f64) {
    let (sin, cos) = (rotation as f64 / DEGREE as f64).to_radians().sin_cos();
    (x * cos - y * sin, x * sin + y * cos)
}

/// Where a place of the slide is, seen from the middle of a shape that isn't turned.
fn within(own: &Geometry, at: (f64, f64)) -> (f64, f64) {
    let from = middle(own);
    around((at.0 - from.0, at.1 - from.1), -own.rotation)
}

/// Where a place in a shape is on the slide. It is said in parts of its size, from -1 to 1.
fn outside(own: &Geometry, (x, y): (f64, f64)) -> (f64, f64) {
    let half = (own.width as f64 / 2., own.height as f64 / 2.);
    let from = middle(own);
    let turned = around((x * half.0, y * half.1), own.rotation);
    (from.0 + turned.0, from.1 + turned.1)
}

/// The corners, from the upper left one and clockwise.
pub fn corners(own: &Geometry) -> [(f64, f64); 4] {
    [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)].map(|at| outside(own, at))
}

fn is_on(own: &Geometry, at: (f64, f64), slack: f64) -> bool {
    let (x, y) = within(own, at);
    let near = |own: f64, size: i64| own.abs() <= size as f64 / 2. + slack;
    near(x, own.width) && near(y, own.height)
}

/// The group that a shape is in, if it is in one: the last one before it that isn't in another.
fn group_of(slide: &Slide, at: usize) -> Option<usize> {
    if !slide.shapes[at].grouped {
        return None;
    }
    let mut before = slide.shapes[..at].iter();
    before.rposition(|own| own.kind == ShapeKind::Group && !own.grouped)
}

/// Which shape somebody means who points there: the one in front. Of a group it is the whole,
/// and only if that is chosen already, the one in it. `slack` is how far beside it still counts,
/// since a line has no width.
pub fn hit(slide: &Slide, at: (f64, f64), slack: f64, chosen: Option<u32>) -> Option<u32> {
    let mut all = slide.shapes.iter().enumerate().rev();
    let (found, own) = all.find(|(_, own)| {
        let there = own.geometry.is_some_and(|own| is_on(&own, at, slack));
        // What is in a group says where it is by itself.
        there && own.kind != ShapeKind::Group
    })?;
    let group = group_of(slide, found).map(|group| &slide.shapes[group]);
    let inside = group.is_none_or(|group| {
        let mut own = slide.shapes.iter().enumerate();
        let is_in = own.any(|(at, one)| {
            let same = group_of(slide, at).is_some_and(|own| slide.shapes[own].id == group.id);
            same && Some(one.id) == chosen
        });
        Some(group.id) == chosen || is_in
    });
    Some(match group.filter(|_| !inside) {
        Some(group) => group.id,
        None => own.id,
    })
}

// --- By the pointer ---

/// What somebody can take hold of around a chosen shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Grip {
    /// A side or a corner, as -1, 0 and 1 to the right and down.
    Edge(i8, i8),
    /// Above it, to turn it.
    Turn,
}

/// The sides and corners, clockwise from the upper left one.
pub const EDGES: [Grip; 8] = [
    Grip::Edge(-1, -1),
    Grip::Edge(0, -1),
    Grip::Edge(1, -1),
    Grip::Edge(1, 0),
    Grip::Edge(1, 1),
    Grip::Edge(0, 1),
    Grip::Edge(-1, 1),
    Grip::Edge(-1, 0),
];

/// Where each grip of a shape is. The one for turning stands `away` above it.
pub fn grips(shape: &Shape, away: f64) -> Vec<(Grip, (f64, f64))> {
    let (Some(own), can) = (shape.geometry, can(shape)) else {
        return vec![];
    };
    let edges = EDGES.into_iter().filter_map(|grip| {
        let Grip::Edge(x, y) = grip else { return None };
        // A level line has no height that could grow.
        let grows = (x == 0 || own.width > 0) && (y == 0 || own.height > 0);
        let both = own.width > 0 && own.height > 0;
        let shown = grows && (both || (x == 0) != (y == 0));
        shown.then(|| (grip, outside(&own, (f64::from(x), f64::from(y)))))
    });
    let mut all: Vec<_> = edges.filter(|_| can.sizes).collect();
    if can.turns {
        let from = middle(&own);
        let up = around((0., -(own.height as f64 / 2. + away)), own.rotation);
        all.push((Grip::Turn, (from.0 + up.0, from.1 + up.1)));
    }
    all
}

/// The same shape so far away. Something of it stays on the slide.
pub fn moved(own: &Geometry, by: (f64, f64), slide: (i64, i64)) -> Geometry {
    let to = |from: i64, by: f64, size: i64, end: i64| {
        let new = from + by.round() as i64;
        let (first, last) = (STAYS - size, end - STAYS);
        // One that is farther out already can still come back.
        new.clamp(first.min(last).min(from), last.max(first).max(from))
    };
    Geometry {
        x: to(own.x, by.0, own.width, slide.0),
        y: to(own.y, by.1, own.height, slide.1),
        ..*own
    }
}

/// With other sides. `fixed` is the side or corner that stays where it is, in parts of the size.
fn resized(own: &Geometry, (width, height): (i64, i64), fixed: (f64, f64)) -> Geometry {
    let stays = outside(own, fixed);
    let new = Geometry {
        width,
        height,
        ..*own
    };
    let there = outside(&new, fixed);
    Geometry {
        x: new.x + (stays.0 - there.0).round() as i64,
        y: new.y + (stays.1 - there.1).round() as i64,
        ..new
    }
}

/// A side or a corner is pulled to this place, and the other side stays. `keeps` leaves the
/// relation of both sides as it is, if a corner is pulled.
pub fn pulled(own: &Geometry, grip: Grip, to: (f64, f64), keeps: bool) -> Geometry {
    let Grip::Edge(right, down) = grip else {
        return turned(own, to, keeps);
    };
    let (x, y) = within(own, to);
    let long = |side: i8, at: f64, size: i64| {
        if side == 0 || size == 0 {
            return size as f64;
        }
        (f64::from(side) * at + size as f64 / 2.).max(LEAST as f64)
    };
    let (mut width, mut height) = (long(right, x, own.width), long(down, y, own.height));
    let corner = right != 0 && down != 0 && own.width > 0 && own.height > 0;
    if keeps && corner {
        let (old_width, old_height) = (own.width as f64, own.height as f64);
        let grown = (width / old_width).max(height / old_height);
        // Neither side may become too short by that.
        let grown = grown.max(LEAST as f64 / old_width.min(old_height));
        (width, height) = (old_width * grown, old_height * grown);
    }
    let size = (width.round() as i64, height.round() as i64);
    resized(own, size, (-f64::from(right), -f64::from(down)))
}

/// Turned so that its upper side looks to this place. `steps` goes by 15 degrees.
pub fn turned(own: &Geometry, to: (f64, f64), steps: bool) -> Geometry {
    let from = middle(own);
    let (x, y) = (to.0 - from.0, to.1 - from.1);
    if x == 0. && y == 0. {
        return *own;
    }
    let step = if steps { 15 } else { 1 };
    let turn = (x.atan2(-y).to_degrees() / f64::from(step)).round() as i64 * i64::from(step);
    Geometry {
        rotation: (turn * DEGREE).rem_euclid(TURN),
        ..*own
    }
}

/// Where something in a group comes to be when the whole goes from `was` to `now`.
fn along(was: &Geometry, now: &Geometry, own: &Geometry) -> Geometry {
    let grown = |new: i64, old: i64| match old {
        0 => 1.,
        old => new as f64 / old as f64,
    };
    let (across, down) = (grown(now.width, was.width), grown(now.height, was.height));
    let at = within(was, middle(own));
    let at = around((at.0 * across, at.1 * down), now.rotation);
    let from = middle(now);
    let (width, height) = (own.width as f64 * across, own.height as f64 * down);
    let long = |size: f64| size.round() as i64;
    Geometry {
        x: long(from.0 + at.0 - width / 2.),
        y: long(from.1 + at.1 - height / 2.),
        width: long(width),
        height: long(height),
        rotation: (own.rotation + now.rotation - was.rotation).rem_euclid(TURN),
        ..*own
    }
}

/// Where everything on the slide is once this shape is there. What a group holds goes along.
pub fn preview(slide: &Slide, id: u32, now: Geometry) -> Vec<Option<Geometry>> {
    let all = slide.shapes.iter().enumerate();
    let own = slide.shapes.iter().position(|own| own.id == id);
    let was = own.and_then(|own| slide.shapes[own].geometry);
    let is_group = own.is_some_and(|own| slide.shapes[own].kind == ShapeKind::Group);
    all.map(|(at, shape)| {
        if Some(at) == own {
            return Some(now);
        }
        let inside = is_group && group_of(slide, at) == own;
        match (shape.geometry, was) {
            (Some(shape), Some(was)) if inside => Some(along(&was, &now, &shape)),
            (shape, _) => shape,
        }
    })
    .collect()
}

// --- By the keyboard, and by buttons ---

/// One press, for whoever uses no pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Nudge {
    /// So many steps to the right and down.
    Move(i8, i8),
    /// So many steps wider and higher. The upper left corner stays.
    Grow(i8, i8),
    /// So many times 15 degrees to the right.
    Turn(i8),
}

/// Nothing if the shape can't do that.
pub fn nudged(shape: &Shape, by: Nudge, fine: bool, slide: (i64, i64)) -> Option<Geometry> {
    let (own, can) = (shape.geometry?, can(shape));
    let step = if fine { FINE } else { STEP };
    match by {
        Nudge::Move(x, y) if can.moves => {
            let by = (f64::from(x) * step as f64, f64::from(y) * step as f64);
            Some(moved(&own, by, slide))
        }
        Nudge::Grow(x, y) if can.sizes => {
            let long = |size: i64, by: i8| match size {
                0 => 0,
                size => (size + i64::from(by) * step).max(LEAST.min(size)),
            };
            let size = (long(own.width, x), long(own.height, y));
            Some(resized(&own, size, (-1., -1.)))
        }
        Nudge::Turn(by) if can.turns => {
            let turn = i64::from(by) * if fine { 1 } else { 15 } * DEGREE;
            let rotation = (own.rotation + turn).rem_euclid(TURN);
            Some(Geometry { rotation, ..own })
        }
        _ => None,
    }
}

/// What a key does with the chosen shape: the arrows move it, with Control or Command they make
/// it larger or smaller, and the brackets turn it.
pub fn key(name: &str, sizes: bool) -> Option<Nudge> {
    let (x, y) = match name {
        "left" => (-1, 0),
        "right" => (1, 0),
        "up" => (0, -1),
        "down" => (0, 1),
        "[" if !sizes => return Some(Nudge::Turn(-1)),
        "]" if !sizes => return Some(Nudge::Turn(1)),
        _ => return None,
    };
    Some(if sizes {
        Nudge::Grow(x, y)
    } else {
        Nudge::Move(x, y)
    })
}

/// The next shape from back to front, or the one before, for whoever goes through them with a
/// key. Those in a group come too, since they can be painted.
pub fn next(slide: &Slide, chosen: Option<u32>, back: bool) -> Option<u32> {
    let count = slide.shapes.len();
    let here = chosen.and_then(|id| slide.shapes.iter().position(|own| own.id == id));
    let at = match (here, back) {
        (None, false) => 0,
        (None, true) => count.checked_sub(1)?,
        (Some(at), false) => (at + 1) % count,
        (Some(at), true) => (at + count - 1) % count,
    };
    slide.shapes.get(at).map(|own| own.id)
}

// --- As steps ---

/// Puts a shape there. Nothing if it is there already.
pub fn put(slide: usize, shape: &Shape, to: Geometry) -> Option<Edits> {
    if shape.geometry == Some(to) {
        return None;
    }
    Some(Edits::Deck(vec![SlideEdit::PlaceShape {
        slide,
        shape: shape.id,
        seen: shape.geometry,
        geometry: to,
    }]))
}

/// Colours that are offered, with their names. The first is none.
pub const COLORS: [(&str, Option<&str>); 9] = [
    ("None", None),
    ("White", Some("ffffff")),
    ("Grey", Some("9aa0a6")),
    ("Black", Some("202124")),
    ("Red", Some("d93025")),
    ("Orange", Some("f29900")),
    ("Green", Some("188038")),
    ("Blue", Some("1a73e8")),
    ("Purple", Some("9334e6")),
];

/// How thick a line can be, with its name.
pub const WIDTHS: [(&str, u32); 3] = [("Thin", 12_700), ("Medium", 28_575), ("Thick", 57_150)];

fn paint(color: Option<&str>) -> Paint {
    color.map_or(Paint::None, |color| Paint::Solid {
        color: color.to_owned(),
    })
}

/// Whether this is how it is painted. A colour can be written with large letters too.
fn is_painted(own: Option<&Paint>, color: Option<&str>) -> bool {
    match (own, color) {
        (Some(Paint::None), None) => true,
        (Some(Paint::Solid { color: own }), Some(color)) => own.eq_ignore_ascii_case(color),
        _ => false,
    }
}

/// One way to paint a shape.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    /// For the ID of a button, such as `fill.red`.
    pub key: String,
    pub words: String,
    /// It is so already.
    pub on: bool,
    pub color: Option<&'static str>,
    pub edits: Edits,
}

/// How a shape can be painted: what is inside, its line, and how thick that is.
pub fn looks(slide: usize, shape: &Shape) -> Vec<Look> {
    let can = can(shape);
    let style = |fill: Option<Paint>, line: Option<Line>| {
        Edits::Deck(vec![SlideEdit::StyleShape {
            slide,
            shape: shape.id,
            fill,
            line,
        }])
    };
    let mut all = vec![];
    let low = str::to_lowercase;
    for (name, color) in COLORS.iter().filter(|_| can.fills) {
        all.push(Look {
            key: format!("fill.{}", low(name)),
            words: format!("Fill: {}", low(name)),
            on: is_painted(shape.fill.as_ref(), *color),
            color: *color,
            edits: style(Some(paint(*color)), None),
        });
    }
    for (name, color) in COLORS.iter().filter(|_| can.lines) {
        let line = Line {
            paint: Some(paint(*color)),
            width: None,
        };
        all.push(Look {
            key: format!("line.{}", low(name)),
            words: format!("Line: {}", low(name)),
            on: is_painted(shape.line.paint.as_ref(), *color),
            color: *color,
            edits: style(None, Some(line)),
        });
    }
    // Without a line there is nothing that could be thick.
    let lined = matches!(shape.line.paint, Some(Paint::Solid { .. }));
    for (name, width) in WIDTHS.iter().filter(|_| can.lines && lined) {
        let line = Line {
            paint: None,
            width: Some(*width),
        };
        all.push(Look {
            key: format!("width.{}", low(name)),
            words: format!("{name} line"),
            on: shape.line.width == Some(*width),
            color: None,
            edits: style(None, Some(line)),
        });
    }
    all
}

/// Shows steps like these before the server has said what they come to. What the next step says
/// about where a shape was has to count from the last one.
pub fn show(content: &mut Content, edits: &Edits) {
    let (Content::Deck(deck), Edits::Deck(steps)) = (content, edits) else {
        return;
    };
    for step in steps {
        let (at, id) = match step {
            SlideEdit::PlaceShape { slide, shape, .. }
            | SlideEdit::StyleShape { slide, shape, .. } => (*slide, *shape),
            _ => continue,
        };
        let Some(slide) = deck.slides.get_mut(at) else {
            continue;
        };
        if let SlideEdit::PlaceShape { geometry, .. } = step {
            let places = preview(slide, id, *geometry);
            for (shape, place) in slide.shapes.iter_mut().zip(places) {
                shape.geometry = place;
            }
        }
        let Some(shape) = slide.shapes.iter_mut().find(|shape| shape.id == id) else {
            continue;
        };
        match step {
            SlideEdit::PlaceShape { .. } => shape.inherited = false,
            SlideEdit::StyleShape { fill, line, .. } => {
                if fill.is_some() {
                    shape.fill.clone_from(fill);
                }
                if let Some(line) = line {
                    let own = &mut shape.line;
                    own.paint = line.paint.clone().or(own.paint.take());
                    own.width = line.width.or(own.width);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::documents::{Deck, SlideParagraph};

    const SLIDE: (i64, i64) = (9_144_000, 5_143_500);

    fn geometry(x: i64, y: i64, width: i64, height: i64) -> Geometry {
        Geometry {
            x,
            y,
            width,
            height,
            ..Geometry::default()
        }
    }

    fn one(id: u32, kind: ShapeKind, own: Option<Geometry>) -> Shape {
        Shape {
            id,
            name: String::new(),
            kind,
            placeholder: None,
            geometry: own,
            inherited: false,
            grouped: false,
            fill: None,
            shade: None,
            image: None,
            line: Line::default(),
            text: None,
            paragraphs: vec![],
        }
    }

    fn deck(shapes: Vec<Shape>) -> Content {
        Content::Deck(Deck {
            width: SLIDE.0,
            height: SLIDE.1,
            layouts: vec![],
            slides: vec![Slide {
                hidden: false,
                layout: None,
                notes: false,
                background: None,
                shapes,
            }],
        })
    }

    fn near(a: (f64, f64), b: (f64, f64)) -> bool {
        (a.0 - b.0).abs() < 2. && (a.1 - b.1).abs() < 2.
    }

    #[test]
    fn the_shape_in_front_is_meant_and_a_group_first_as_a_whole() {
        let back = one(1, ShapeKind::Shape, Some(geometry(0, 0, 1000, 1000)));
        let group = one(2, ShapeKind::Group, Some(geometry(500, 500, 1000, 1000)));
        let mut inside = one(3, ShapeKind::Picture, Some(geometry(500, 500, 400, 400)));
        inside.grouped = true;
        let line = one(4, ShapeKind::Connector, Some(geometry(2000, 0, 1000, 0)));
        let content = deck(vec![back, group, inside, line]);
        let own = slide(&content, 0).unwrap();
        assert_eq!(hit(own, (100., 100.), 0., None), Some(1));
        assert_eq!(hit(own, (600., 600.), 0., None), Some(2));
        assert_eq!(hit(own, (600., 600.), 0., Some(2)), Some(3));
        // Whoever is in the group stays in it.
        assert_eq!(hit(own, (600., 600.), 0., Some(3)), Some(3));
        // Between what is in the group, the shape behind it is meant.
        assert_eq!(hit(own, (950., 950.), 0., None), Some(1));
        // A line has no height, so near it is on it.
        assert_eq!(hit(own, (2500., 30.), 0., None), None);
        assert_eq!(hit(own, (2500., 30.), 50., None), Some(4));
        // The keyboard comes to all of them, and round again.
        let mut chosen = None;
        let order: Vec<u32> = (0..5)
            .map(|_| {
                chosen = next(own, chosen, false);
                chosen.unwrap()
            })
            .collect();
        assert_eq!(order, [1, 2, 3, 4, 1]);
        assert_eq!(next(own, Some(1), true), Some(4));
        let empty = deck(vec![]);
        assert_eq!(next(slide(&empty, 0).unwrap(), None, true), None);
        assert_eq!(next(slide(&empty, 0).unwrap(), None, false), None);
    }

    #[test]
    fn the_other_side_stays_where_it_is_also_on_a_turned_shape() {
        for turn in [0, 30, 90, 200] {
            let own = Geometry {
                rotation: turn * DEGREE,
                ..geometry(1_000_000, 900_000, 2_000_000, 1_000_000)
            };
            for grip in EDGES {
                let Grip::Edge(x, y) = grip else {
                    unreachable!()
                };
                let (x, y) = (f64::from(x), f64::from(y));
                let from = outside(&own, (x, y));
                // Farther out along its own sides, by a tenth.
                let to = outside(&own, (x * 1.2, y * 1.2));
                let new = pulled(&own, grip, to, false);
                assert!(near(outside(&new, (x, y)), to), "{turn} {grip:?}");
                let (stays, stayed) = (outside(&own, (-x, -y)), outside(&new, (-x, -y)));
                assert!(near(stays, stayed), "{turn} {grip:?}");
                assert_eq!(new.rotation, own.rotation);
                // Back again, it is what it was.
                let back = pulled(&new, grip, from, false);
                assert!((back.width - own.width).abs() < 3 && (back.x - own.x).abs() < 3);
            }
        }
    }

    #[test]
    fn nothing_becomes_too_small_or_gets_lost() {
        let own = geometry(1_000_000, 1_000_000, 2_000_000, 1_000_000);
        let corner = Grip::Edge(1, 1);
        // Pulled past the other corner.
        let new = pulled(&own, corner, (0., 0.), false);
        assert_eq!((new.width, new.height), (LEAST, LEAST));
        assert_eq!((new.x, new.y), (own.x, own.y));
        let new = pulled(&own, corner, (0., 0.), true);
        assert_eq!((new.width, new.height), (2 * LEAST, LEAST));
        let new = pulled(&own, corner, (5_000_000., 2_100_000.), true);
        assert_eq!(new.width, 2 * new.height);
        // Far off to each side, something of it can still be taken hold of.
        for by in [(-1e9, 0.), (1e9, 0.), (0., -1e9), (0., 1e9)] {
            let new = moved(&own, by, SLIDE);
            let across = (new.x + new.width).min(SLIDE.0) - new.x.max(0);
            let down = (new.y + new.height).min(SLIDE.1) - new.y.max(0);
            assert!(across >= STAYS && down >= STAYS, "{by:?}: {new:?}");
        }
        // One that a file has far away can come back, and goes no farther.
        let lost = geometry(20_000_000, 0, 100, 100);
        assert_eq!(moved(&lost, (1e6, 0.), SLIDE).x, lost.x);
        assert_eq!(moved(&lost, (-1e6, 0.), SLIDE).x, 19_000_000);
    }

    #[test]
    fn a_shape_is_turned_by_what_looks_up() {
        let own = geometry(0, 0, 2000, 1000);
        for (to, turn) in [
            ((1000., -500.), 0),
            ((5000., 500.), 90),
            ((1000., 5000.), 180),
            ((-5000., 500.), 270),
        ] {
            assert_eq!(degrees(&turned(&own, to, false)), turn);
        }
        let near = turned(&own, (1100., -500.), true);
        assert_eq!(degrees(&near) % 15, 0);
        // The place that turns it lies above it, also when it is turned.
        let mut shape = one(1, ShapeKind::Shape, Some(own));
        for turn in [0, 45, 300] {
            let rotation = turn * DEGREE;
            shape.geometry = Some(Geometry { rotation, ..own });
            let grips = grips(&shape, 700.);
            let (_, at) = grips.iter().find(|(grip, _)| *grip == Grip::Turn).unwrap();
            assert_eq!(degrees(&turned(&own, *at, false)), turn);
            assert_eq!(grips.len(), 9);
        }
    }

    #[test]
    fn keys_do_what_the_pointer_does() {
        let own = geometry(1_000_000, 1_000_000, 2_000_000, 1_000_000);
        let shape = one(1, ShapeKind::Shape, Some(own));
        let press = |name: &str, sizes: bool, fine: bool| {
            nudged(&shape, key(name, sizes).unwrap(), fine, SLIDE).unwrap()
        };
        assert_eq!(press("right", false, false).x, own.x + STEP);
        assert_eq!(press("up", false, true).y, own.y - FINE);
        let wider = press("right", true, false);
        assert_eq!((wider.x, wider.width), (own.x, own.width + STEP));
        assert_eq!(press("up", true, false).height, own.height - STEP);
        assert_eq!(degrees(&press("]", false, false)), 15);
        assert_eq!(degrees(&press("[", false, true)), 359);
        assert_eq!(key("a", false), None);
        // Down to the least, and not below.
        let small = one(1, ShapeKind::Shape, Some(geometry(0, 0, LEAST, 3)));
        let less = nudged(&small, Nudge::Grow(-1, -1), false, SLIDE).unwrap();
        assert_eq!((less.width, less.height), (LEAST, 3));
    }

    #[test]
    fn what_a_shape_cannot_do_is_not_offered_and_says_why() {
        let own = Some(geometry(0, 0, 1000, 1000));
        let table = one(1, ShapeKind::Table, own);
        let all = can(&table);
        assert!(all.moves && !all.sizes && !all.turns && !all.fills && all.why.is_some());
        assert!(nudged(&table, Nudge::Grow(1, 0), false, SLIDE).is_none());
        assert!(grips(&table, 0.).is_empty() && looks(0, &table).is_empty());
        let mut inside = one(1, ShapeKind::Shape, own);
        inside.grouped = true;
        assert!(!can(&inside).moves && can(&inside).fills);
        assert!(!can(&one(1, ShapeKind::Shape, None)).moves);
        // A level line grows only to its sides.
        let line = one(1, ShapeKind::Connector, Some(geometry(0, 0, 1000, 0)));
        let grips: Vec<Grip> = grips(&line, 0.).into_iter().map(|own| own.0).collect();
        assert_eq!(grips, [Grip::Edge(1, 0), Grip::Edge(-1, 0), Grip::Turn]);
        let longer = pulled(&line.geometry.unwrap(), grips[0], (90_000., 5000.), false);
        assert_eq!((longer.width, longer.height), (90_000, 0));
    }

    #[test]
    fn steps_are_shown_at_once_and_the_next_one_counts_from_there() {
        let from = geometry(0, 0, 1000, 1000);
        let mut content = deck(vec![one(7, ShapeKind::Shape, Some(from))]);
        let own = |content: &Content| shape(content, 0, 7).unwrap().clone();
        assert_eq!(put(0, &own(&content), from), None);
        let to = geometry(5, 5, 1000, 1000);
        let first = put(0, &own(&content), to).unwrap();
        show(&mut content, &first);
        let second = put(0, &own(&content), from).unwrap();
        let Edits::Deck(steps) = &second else {
            panic!("{second:?}");
        };
        assert!(matches!(steps[0], SlideEdit::PlaceShape { seen, .. } if seen == Some(to)));

        let red = |content: &Content, key: &str| {
            let all = looks(0, &own(content)).into_iter();
            all.filter(|look| look.key.starts_with(key))
                .collect::<Vec<_>>()
        };
        // Nothing is thick before there is a line.
        assert!(red(&content, "width.").is_empty());
        for key in ["fill.red", "line.blue"] {
            let look = red(&content, key).remove(0);
            assert!(!look.on);
            show(&mut content, &look.edits);
            assert!(red(&content, key)[0].on, "{key}");
        }
        let thick = red(&content, "width.thick").remove(0);
        show(&mut content, &thick.edits);
        let own = own(&content);
        // Its colour stays when it becomes thick.
        assert!(is_painted(own.line.paint.as_ref(), Some("1A73E8")));
        assert_eq!(own.line.width, Some(57_150));
    }

    #[test]
    fn what_a_group_holds_goes_along_with_it() {
        let whole = geometry(1000, 1000, 2000, 1000);
        let group = one(1, ShapeKind::Group, Some(whole));
        let mut inside = one(2, ShapeKind::Shape, Some(geometry(1000, 1000, 1000, 500)));
        inside.grouped = true;
        let beside = one(3, ShapeKind::Shape, Some(geometry(0, 0, 10, 10)));
        let content = deck(vec![group, inside, beside]);
        let own = slide(&content, 0).unwrap();
        let there = |now: Geometry| {
            let all = preview(own, 1, now);
            assert_eq!((all[0], all[2]), (Some(now), own.shapes[2].geometry));
            all[1].unwrap()
        };
        assert_eq!(there(geometry(0, 0, 2000, 1000)), geometry(0, 0, 1000, 500));
        // Twice as wide: it fills the same part of the group.
        let wide = there(geometry(1000, 1000, 4000, 1000));
        assert_eq!(wide, geometry(1000, 1000, 2000, 500));
        // On its head, the upper left part is the lower right one.
        let rotation = 180 * DEGREE;
        let turned = there(Geometry { rotation, ..whole });
        let there = geometry(2000, 1500, 1000, 500);
        assert_eq!(turned, Geometry { rotation, ..there });
        // Something in the group doesn't take the others along.
        let all = preview(own, 2, geometry(9, 9, 9, 9));
        assert_eq!(all[0], own.shapes[0].geometry);
    }

    #[test]
    fn a_shape_is_told_in_words() {
        let mut title = one(1, ShapeKind::Shape, None);
        title.placeholder = Some("ctrTitle".into());
        title.text = Some(0);
        assert_eq!(name(&title), "Title");
        for text in ["", "Harbour plan"] {
            title.paragraphs.push(SlideParagraph {
                text: text.into(),
                locked: vec![],
                runs: vec![],
                align: None,
                level: 0,
                list: None,
            });
        }
        assert_eq!(name(&title), "Title: Harbour plan");
        let own = Geometry {
            rotation: 15 * DEGREE,
            ..geometry(-40, 2 * CENTIMETRE, 5 * CENTIMETRE / 2, CENTIMETRE)
        };
        assert_eq!(
            place(&own),
            "0 cm from the left, 2 cm from the top, 2.5 by 1 cm, turned by 15°"
        );
    }
}
