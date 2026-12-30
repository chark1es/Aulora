//! A presentation as the Slides API gives it, and as the wire's deck. Google names every
//! slide and shape by a text that stays. The wire counts slides, and shapes by a number,
//! which here is their place in the slide, from back to front and into each group.
use super::super::edit::Refusal;
use super::{
    doc::{BREAK, OBJECT, Par, Unit, shown},
    whole::{Whole, whole},
};
use aulora_api::documents::{
    self as wire, Align, Geometry, Line, ListItem, ListKind, Paint, ShapeKind, SlideParagraph,
    TextFormat,
};
use serde::{Deserialize, de::IgnoredAny};
use serde_json::Value;

/// Everything that is shown or that an edit needs, and of the masters only their colours.
pub(super) const FIELDS: &str = "revisionId,pageSize,masters(objectId,pageProperties(pageBackgroundFill,colorScheme)),\
    layouts(objectId,pageProperties(pageBackgroundFill),layoutProperties(masterObjectId,displayName)),\
    slides(objectId,pageElements,pageProperties(pageBackgroundFill),slideProperties(layoutObjectId,masterObjectId,isSkipped,\
    notesPage(pageElements(shape(placeholder(type),text)))))";
/// EMU in a point.
const POINT: f64 = 12_700.0;
/// Groups in groups beyond this aren't looked into.
const DEEP: usize = 20;
const NUMBER: &str = "a number that Google fills in is there";

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawDeck {
    revision_id: Option<String>,
    page_size: RawBox,
    masters: Vec<RawPage>,
    layouts: Vec<RawPage>,
    slides: Vec<RawPage>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawPage {
    object_id: String,
    page_elements: Vec<RawElement>,
    page_properties: RawPageProperties,
    slide_properties: RawSlide,
    layout_properties: RawLayout,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawPageProperties {
    page_background_fill: RawFill,
    color_scheme: RawScheme,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawScheme {
    colors: Vec<RawNamed>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawNamed {
    #[serde(rename = "type")]
    name: String,
    color: RawRgb,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawSlide {
    layout_object_id: String,
    master_object_id: String,
    is_skipped: bool,
    notes_page: Option<Box<RawPage>>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawLayout {
    master_object_id: String,
    display_name: String,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(default)]
struct RawBox {
    width: RawLength,
    height: RawLength,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(default)]
struct RawLength {
    magnitude: f64,
    unit: Measure,
}

/// What a length is counted in.
#[derive(Clone, Copy, Default, Deserialize)]
enum Measure {
    #[default]
    #[serde(rename = "EMU", alias = "UNIT_UNSPECIFIED")]
    Emu,
    #[serde(rename = "PT")]
    Point,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawElement {
    object_id: String,
    size: Option<RawBox>,
    transform: Option<RawTransform>,
    title: String,
    description: String,
    shape: Option<RawShape>,
    image: Option<RawImage>,
    line: Option<RawLineElement>,
    table: Option<IgnoredAny>,
    element_group: Option<RawGroup>,
}

/// What is zero is left out.
#[derive(Clone, Copy, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawTransform {
    scale_x: f64,
    shear_x: f64,
    shear_y: f64,
    scale_y: f64,
    translate_x: f64,
    translate_y: f64,
    unit: Measure,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawGroup {
    children: Vec<RawElement>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawShape {
    text: Option<RawTextContent>,
    shape_properties: RawShapeProperties,
    placeholder: Option<RawPlaceholder>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawPlaceholder {
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawShapeProperties {
    shape_background_fill: Value,
    outline: Value,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawImage {
    image_properties: RawImageProperties,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawImageProperties {
    outline: Value,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawLineElement {
    line_properties: Value,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawLineProperties {
    line_fill: RawFill,
    weight: Option<RawLength>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawOutline {
    outline_fill: RawFill,
    weight: Option<RawLength>,
    property_state: String,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawFill {
    solid_fill: Option<RawSolid>,
    property_state: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawSolid {
    color: RawColor,
    alpha: Option<f64>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawColor {
    rgb_color: Option<RawRgb>,
    theme_color: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawRgb {
    red: f64,
    green: f64,
    blue: f64,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawTextContent {
    text_elements: Vec<RawPiece>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawPiece {
    start_index: u32,
    end_index: u32,
    paragraph_marker: Option<RawMarker>,
    text_run: Option<RawRun>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawMarker {
    style: Value,
    bullet: Option<Value>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawParagraph {
    alignment: String,
    direction: String,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawBullet {
    nesting_level: u8,
    glyph: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawRun {
    content: String,
    style: Value,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawStyle {
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    strikethrough: Option<bool>,
    font_size: Option<RawLength>,
    foreground_color: Option<RawInk>,
    weighted_font_family: Option<RawFont>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawInk {
    opaque_color: RawColor,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawFont {
    font_family: String,
}

// --- Places ---

/// Where a point of a shape's own box comes to be on the slide, in EMU.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Affine {
    pub scale_x: f64,
    pub shear_x: f64,
    pub shear_y: f64,
    pub scale_y: f64,
    pub x: f64,
    pub y: f64,
}

/// The size of a shape before its transform.
pub(super) type Extent = (f64, f64);

impl Affine {
    const NONE: Self = Self {
        scale_x: 1.0,
        shear_x: 0.0,
        shear_y: 0.0,
        scale_y: 1.0,
        x: 0.0,
        y: 0.0,
    };

    /// What `inner` does, and then this.
    fn around(&self, inner: &Self) -> Self {
        let at = |x: f64, y: f64| {
            (
                self.scale_x * x + self.shear_x * y,
                self.shear_y * x + self.scale_y * y,
            )
        };
        let first = at(inner.scale_x, inner.shear_y);
        let second = at(inner.shear_x, inner.scale_y);
        let place = at(inner.x, inner.y);
        Self {
            scale_x: first.0,
            shear_y: first.1,
            shear_x: second.0,
            scale_y: second.1,
            x: place.0 + self.x,
            y: place.1 + self.y,
        }
    }

    /// As an Office file says it: a box, turned around its middle. `None` for one that is
    /// slanted or has no extent, which can't be said like that.
    pub fn geometry(&self, (width, height): Extent) -> Option<Geometry> {
        let (across, down) = (
            self.scale_x.hypot(self.shear_y),
            self.shear_x.hypot(self.scale_y),
        );
        let lean = self.scale_x * self.shear_x + self.shear_y * self.scale_y;
        if across * down <= f64::EPSILON || lean.abs() > 0.001 * across * down {
            return None;
        }
        let flipped = self.scale_x * self.scale_y - self.shear_x * self.shear_y < 0.0;
        // Flipped one way and turned is the other way and turned further. The smaller turn
        // is what somebody means.
        let upright = self.shear_y.atan2(self.scale_x).to_degrees();
        let beside = (-self.shear_y).atan2(-self.scale_x).to_degrees();
        let sideways = flipped && beside.abs() <= upright.abs();
        let turn = if sideways { beside } else { upright };
        let rotation = (turn * 60_000.0).round() as i64;
        let (across, down) = (width * across, height * down);
        let middle_x = (self.scale_x * width + self.shear_x * height) / 2.0 + self.x;
        let middle_y = (self.shear_y * width + self.scale_y * height) / 2.0 + self.y;
        Some(Geometry {
            x: (middle_x - across / 2.0).round() as i64,
            y: (middle_y - down / 2.0).round() as i64,
            width: across.round() as i64,
            height: down.round() as i64,
            rotation: rotation.rem_euclid(21_600_000),
            flip_horizontal: sideways,
            flip_vertical: flipped && !sideways,
        })
    }

    /// The other way round, for a shape of this extent. `None` if no transform does it.
    pub fn of(geometry: &Geometry, (width, height): Extent) -> Option<Self> {
        let scale = |new: i64, own: f64| match (new, own > 0.0) {
            (new, true) if new > 0 => Some(new as f64 / own),
            // A line that is level has no height, and keeps it so.
            (0, false) => Some(1.0),
            _ => None,
        };
        let sign = |flipped: bool| if flipped { -1.0 } else { 1.0 };
        let across = scale(geometry.width, width)? * sign(geometry.flip_horizontal);
        let down = scale(geometry.height, height)? * sign(geometry.flip_vertical);
        let turn = (geometry.rotation as f64 / 60_000.0).to_radians();
        let (sin, cos) = turn.sin_cos();
        let made = Self {
            scale_x: across * cos,
            shear_y: across * sin,
            shear_x: -down * sin,
            scale_y: down * cos,
            x: 0.0,
            y: 0.0,
        };
        let middle = |from: i64, size: i64| from as f64 + size as f64 / 2.0;
        Some(Self {
            x: middle(geometry.x, geometry.width)
                - (made.scale_x * width + made.shear_x * height) / 2.0,
            y: middle(geometry.y, geometry.height)
                - (made.shear_y * width + made.scale_y * height) / 2.0,
            ..made
        })
    }
}

// --- What was read ---

#[derive(Clone, Debug)]
pub(super) struct Deck {
    /// None if the person may only read it.
    pub revision: Option<String>,
    pub width: i64,
    pub height: i64,
    /// By ID, the first one first.
    pub masters: Vec<String>,
    pub layouts: Vec<Layout>,
    pub slides: Vec<Slide>,
    /// Every look of a letter, as far as it is shown here. The first says nothing.
    pub looks: Vec<TextFormat>,
    /// For each of those everything that Google says of it, such as a colour of the theme. **Whoever
    /// compares looks takes these.**
    pub whole_looks: Vec<Whole>,
}

#[derive(Clone, Debug)]
pub(super) struct Layout {
    pub id: String,
    pub master: String,
    name: String,
}

#[derive(Clone, Debug)]
pub(super) struct Slide {
    pub id: String,
    pub master: String,
    hidden: bool,
    layout: Option<usize>,
    notes: bool,
    pub shapes: Vec<Shape>,
    background: Option<wire::Background>,
    /// This edit makes it, so nobody knows yet what Google puts on it.
    pub fresh: bool,
    /// With its pictures, its tables and the speaker's notes. The API doesn't tell of
    /// animations.
    pub whole: Whole,
}

#[derive(Clone, Debug)]
pub(super) struct Shape {
    pub id: String,
    name: String,
    pub kind: ShapeKind,
    placeholder: Option<String>,
    pub extent: Extent,
    pub geometry: Option<Geometry>,
    pub grouped: bool,
    pub fill: Option<Paint>,
    pub line: Line,
    /// Everything that Google says of both, such as a colour of the theme, how much shines through, and
    /// dashes. **Whoever compares them takes these.**
    pub whole_fill: Whole,
    pub whole_line: Whole,
    /// `None` for what can't hold text. An empty text is one empty paragraph.
    pub text: Option<Vec<Par>>,
    /// Its places are what Google says they are.
    pub exact: bool,
    /// This edit moved it.
    pub moved: bool,
}

fn emu(length: RawLength) -> f64 {
    match length.unit {
        Measure::Emu => length.magnitude,
        Measure::Point => length.magnitude * POINT,
    }
}

/// Six digits. `None` for a colour of the theme, which has none of its own.
fn color(raw: &RawColor) -> Option<String> {
    raw.rgb_color.as_ref().map(written)
}

fn written(RawRgb { red, green, blue }: &RawRgb) -> String {
    let part = |value: &f64| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("{:02x}{:02x}{:02x}", part(red), part(green), part(blue))
}

/// What is behind a slide: what it says itself, or else its layout or its master. A picture there
/// has only an address that ends soon, so nobody says what it is.
fn background(pages: [Option<&RawPage>; 3]) -> Option<wire::Background> {
    let master = pages[2];
    let mut fills = pages
        .into_iter()
        .flatten()
        .map(|page| &page.page_properties.page_background_fill);
    let own = fills.find(|fill| fill.solid_fill.is_some())?;
    let own = &own.solid_fill.as_ref()?.color;
    let named = || {
        let name = match own.theme_color.as_str() {
            "BACKGROUND1" => "LIGHT1",
            "BACKGROUND2" => "LIGHT2",
            "TEXT1" => "DARK1",
            "TEXT2" => "DARK2",
            other => other,
        };
        let mut all = master?.page_properties.color_scheme.colors.iter();
        all.find(|one| one.name == name)
            .map(|one| written(&one.color))
    };
    Some(wire::Background {
        color: Some(color(own).or_else(named)?),
        image: None,
    })
}

fn paint(fill: &RawFill, state: &str) -> Option<Paint> {
    if state == "NOT_RENDERED" {
        return Some(Paint::None);
    }
    let solid = fill.solid_fill.as_ref()?;
    // Seen through, it would be another colour.
    let whole = solid.alpha.is_none_or(|alpha| alpha >= 1.0);
    let color = color(&solid.color).filter(|_| whole)?;
    Some(Paint::Solid { color })
}

fn weight(length: Option<RawLength>) -> Option<u32> {
    length.map(|length| emu(length).round() as u32)
}

fn outline(raw: &RawOutline) -> Line {
    Line {
        paint: paint(&raw.outline_fill, &raw.property_state),
        width: weight(raw.weight),
    }
}

/// As an Office file calls it.
fn placeholder(kind: &str) -> Option<String> {
    let name = match kind {
        "" | "NONE" => return None,
        "TITLE" => "title",
        "CENTERED_TITLE" => "ctrTitle",
        "SUBTITLE" => "subTitle",
        "BODY" => "body",
        "OBJECT" => "obj",
        "PICTURE" => "pic",
        "CLIP_ART" => "clipArt",
        "CHART" => "chart",
        "TABLE" => "tbl",
        "DIAGRAM" => "dgm",
        "MEDIA" => "media",
        "SLIDE_NUMBER" => "sldNum",
        "DATE_AND_TIME" => "dt",
        "FOOTER" => "ftr",
        "HEADER" => "hdr",
        other => return Some(other.to_lowercase()),
    };
    Some(name.into())
}

/// What is known here of something that Google says. The rest only counts for comparing it.
fn parsed<'a, T: Default + Deserialize<'a>>(raw: &'a Value) -> T {
    T::deserialize(raw).unwrap_or_default()
}

/// Nothing at all is the same as nothing to say.
fn all_of(raw: &Value) -> Whole {
    match raw {
        Value::Null => whole([&Value::Object(serde_json::Map::new())]),
        raw => whole([raw]),
    }
}

struct Reader {
    looks: Vec<TextFormat>,
    wholes: Vec<Whole>,
}

impl Reader {
    fn look(&mut self, all: &Value) -> u32 {
        let (raw, all) = (parsed::<RawStyle>(all), all_of(all));
        let size = raw.font_size.map(|size| emu(size) / POINT * 2.0);
        let ink = raw.foreground_color.as_ref();
        let font = raw.weighted_font_family.as_ref();
        let format = TextFormat {
            bold: raw.bold,
            italic: raw.italic,
            underline: raw.underline,
            strike: raw.strikethrough,
            size: size
                .filter(|size| *size > 0.0)
                .map(|size| size.round() as u32),
            color: ink.and_then(|ink| color(&ink.opaque_color)),
            font: font
                .map(|font| font.font_family.clone())
                .filter(|name| !name.is_empty()),
        };
        let mut same = self.wholes.iter().zip(&self.looks);
        let same = same.rposition(|(own, look)| *own == all && *look == format);
        let at = same.unwrap_or_else(|| {
            self.looks.push(format);
            self.wholes.push(all);
            self.looks.len() - 1
        });
        u32::try_from(at).unwrap_or(0)
    }

    /// The paragraphs, and whether each is as long as Google says.
    fn text(&mut self, raw: &RawTextContent) -> (Vec<Par>, bool) {
        let mut pars: Vec<(Par, u32)> = Vec::new();
        let mut exact = true;
        for piece in &raw.text_elements {
            let size = piece.end_index.saturating_sub(piece.start_index);
            if let Some(marker) = &piece.paragraph_marker {
                pars.push((paragraph(marker), size));
                continue;
            }
            let Some((par, _)) = pars.last_mut() else {
                exact = false;
                continue;
            };
            let Some(run) = &piece.text_run else {
                par.units.push(Unit {
                    letter: OBJECT,
                    size,
                    look: 0,
                    link: None,
                    lock: Some(NUMBER),
                });
                continue;
            };
            let look = self.look(&run.style);
            let letters = run.content.strip_suffix('\n').unwrap_or(&run.content);
            exact &= !letters.contains('\n');
            par.units.extend(letters.chars().map(|letter| Unit {
                letter: if letter == BREAK { '\n' } else { letter },
                size: letter.len_utf16() as u32,
                look,
                link: None,
                lock: None,
            }));
        }
        exact &= pars.iter().all(|(par, size)| par.size() == *size);
        let mut pars: Vec<Par> = pars.into_iter().map(|(par, _)| par).collect();
        if pars.is_empty() {
            pars.push(Par::default());
        }
        (pars, exact)
    }

    fn element(
        &mut self,
        raw: &RawElement,
        around: &Affine,
        depth: usize,
        shapes: &mut Vec<Shape>,
    ) {
        let own = raw.transform.map(|it| {
            let place = |value: f64| match it.unit {
                Measure::Emu => value,
                Measure::Point => value * POINT,
            };
            Affine {
                scale_x: it.scale_x,
                shear_x: it.shear_x,
                shear_y: it.shear_y,
                scale_y: it.scale_y,
                x: place(it.translate_x),
                y: place(it.translate_y),
            }
        });
        let whole = around.around(&own.unwrap_or(Affine::NONE));
        let extent = raw.size.map(|size| (emu(size.width), emu(size.height)));
        let known = extent.filter(|_| own.is_some());
        let title = if raw.title.is_empty() {
            &raw.description
        } else {
            &raw.title
        };
        let mut shape = Shape {
            id: raw.object_id.clone(),
            name: title.clone(),
            // A video, a chart of a spreadsheet, word art and what else there may be.
            kind: ShapeKind::Frame,
            placeholder: None,
            extent: extent.unwrap_or_default(),
            geometry: known.and_then(|extent| whole.geometry(extent)),
            grouped: depth > 0,
            fill: None,
            line: Line::default(),
            whole_fill: Whole::default(),
            whole_line: Whole::default(),
            text: None,
            exact: true,
            moved: false,
        };
        if let Some(found) = &raw.shape {
            shape.kind = ShapeKind::Shape;
            let kind = found.placeholder.as_ref().map(|it| it.kind.as_str());
            shape.placeholder = kind.and_then(placeholder);
            let looks = &found.shape_properties;
            let fill: RawFill = parsed(&looks.shape_background_fill);
            shape.fill = paint(&fill, &fill.property_state);
            shape.line = outline(&parsed(&looks.outline));
            shape.whole_fill = all_of(&looks.shape_background_fill);
            shape.whole_line = all_of(&looks.outline);
            let none = RawTextContent::default();
            let (text, exact) = self.text(found.text.as_ref().unwrap_or(&none));
            (shape.text, shape.exact) = (Some(text), exact);
        } else if let Some(found) = &raw.image {
            shape.kind = ShapeKind::Picture;
            shape.line = outline(&parsed(&found.image_properties.outline));
            shape.whole_line = all_of(&found.image_properties.outline);
        } else if let Some(found) = &raw.line {
            shape.kind = ShapeKind::Connector;
            let looks: RawLineProperties = parsed(&found.line_properties);
            shape.line = Line {
                paint: paint(&looks.line_fill, ""),
                width: weight(looks.weight),
            };
            shape.whole_line = all_of(&found.line_properties);
        } else if raw.table.is_some() {
            shape.kind = ShapeKind::Table;
        } else if raw.element_group.is_some() {
            shape.kind = ShapeKind::Group;
        }
        shapes.push(shape);
        if let Some(group) = raw.element_group.as_ref().filter(|_| depth < DEEP) {
            for child in &group.children {
                self.element(child, &whole, depth + 1, shapes);
            }
        }
    }
}

fn paragraph(marker: &RawMarker) -> Par {
    let style: RawParagraph = parsed(&marker.style);
    let right_to_left = style.direction == "RIGHT_TO_LEFT";
    let align = match (style.alignment.as_str(), right_to_left) {
        ("START", false) | ("END", true) => Some(Align::Left),
        ("END", false) | ("START", true) => Some(Align::Right),
        ("CENTER", _) => Some(Align::Center),
        ("JUSTIFIED", _) => Some(Align::Justify),
        _ => None,
    };
    let list = marker.bullet.as_ref().map(|bullet| {
        let bullet: RawBullet = parsed(bullet);
        // Google only gives the sign that is drawn.
        let counts = bullet.glyph.chars().any(char::is_alphanumeric);
        let kind = if counts {
            ListKind::Number
        } else if bullet.glyph.contains(['❏', '☐', '□']) {
            ListKind::Check
        } else {
            ListKind::Bullet
        };
        ListItem {
            kind,
            level: bullet.nesting_level,
        }
    });
    Par {
        align,
        right_to_left,
        list,
        whole: whole([&marker.style].into_iter().chain(&marker.bullet)),
        ..Par::default()
    }
}

/// Whether anybody wrote notes for the speaker.
fn noted(page: &RawPage) -> bool {
    let shapes = page.page_elements.iter().filter_map(|it| it.shape.as_ref());
    let mut body = shapes.filter(|shape| {
        let kind = shape.placeholder.as_ref().map(|it| it.kind.as_str());
        kind == Some("BODY")
    });
    body.any(|shape| {
        let pieces = shape.text.iter().flat_map(|text| &text.text_elements);
        let mut runs = pieces.filter_map(|piece| piece.text_run.as_ref());
        runs.any(|run| !run.content.trim().is_empty())
    })
}

pub(super) fn read(bytes: &[u8]) -> Result<Deck, Refusal> {
    let odd = |_| Refusal::No("Google's answer can't be read".into());
    let raw: RawDeck = serde_json::from_slice(bytes).map_err(odd)?;
    let all: Value = serde_json::from_slice(bytes).map_err(odd)?;
    let layouts: Vec<Layout> = raw
        .layouts
        .iter()
        .map(|page| Layout {
            id: page.object_id.clone(),
            master: page.layout_properties.master_object_id.clone(),
            name: page.layout_properties.display_name.clone(),
        })
        .collect();
    let mut reader = Reader {
        looks: vec![TextFormat::default()],
        wholes: vec![all_of(&Value::Null)],
    };
    let mut slides = Vec::with_capacity(raw.slides.len());
    for (at, page) in raw.slides.iter().enumerate() {
        let known = &page.slide_properties;
        let mut above = raw.layouts.iter();
        let layout = above.find(|it| it.object_id == known.layout_object_id);
        let mut above = raw.masters.iter();
        let master = above.find(|it| it.object_id == known.master_object_id);
        let mut shapes = Vec::with_capacity(page.page_elements.len());
        for element in &page.page_elements {
            reader.element(element, &Affine::NONE, 0, &mut shapes);
        }
        slides.push(Slide {
            id: page.object_id.clone(),
            master: known.master_object_id.clone(),
            hidden: known.is_skipped,
            layout: layouts
                .iter()
                .position(|it| it.id == known.layout_object_id),
            notes: known.notes_page.as_ref().is_some_and(|page| noted(page)),
            shapes,
            background: background([Some(page), layout, master]),
            fresh: false,
            whole: whole([&all["slides"][at]]),
        });
    }
    Ok(Deck {
        revision: raw.revision_id.filter(|id| !id.is_empty()),
        width: emu(raw.page_size.width).round() as i64,
        height: emu(raw.page_size.height).round() as i64,
        masters: raw.masters.into_iter().map(|page| page.object_id).collect(),
        layouts,
        slides,
        looks: reader.looks,
        whole_looks: reader.wholes,
    })
}

// --- For the wire ---

/// The number that the wire has for the shape at this place.
fn number(at: usize) -> u32 {
    u32::try_from(at + 1).unwrap_or(u32::MAX)
}

impl Slide {
    /// A new one with this layout.
    pub fn made(id: String, layout: usize, master: String) -> Self {
        Self {
            id,
            master,
            hidden: false,
            layout: Some(layout),
            notes: false,
            shapes: Vec::new(),
            background: None,
            fresh: true,
            whole: Whole::default(),
        }
    }

    pub fn shape(&self, id: u32) -> Option<usize> {
        let at = (id as usize).checked_sub(1)?;
        (at < self.shapes.len()).then_some(at)
    }

    /// The number of the shape with Google's name.
    pub fn number(&self, id: &str) -> Option<u32> {
        self.shapes.iter().position(|it| it.id == id).map(number)
    }

    /// The place of a text's shape: only some hold any.
    pub fn text(&self, index: usize) -> Option<usize> {
        let holds = self.shapes.iter().enumerate();
        let mut holds = holds.filter(|(_, shape)| shape.text.is_some());
        holds.nth(index).map(|(at, _)| at)
    }

    /// The other way round.
    pub fn text_of(&self, at: usize) -> Option<usize> {
        self.shapes.get(at)?.text.as_ref()?;
        let before = self.shapes[..at].iter();
        Some(before.filter(|shape| shape.text.is_some()).count())
    }
}

impl Shape {
    pub fn texts(&self) -> Vec<String> {
        let pars = self.text.iter().flatten();
        pars.map(Par::text).collect()
    }
}

impl Deck {
    pub fn layouts(&self) -> Vec<wire::Layout> {
        let names = self.layouts.iter().map(|it| it.name.clone());
        names.map(|name| wire::Layout { name }).collect()
    }

    pub fn shown(&self) -> Vec<wire::Slide> {
        let slides = self.slides.iter();
        slides.map(|slide| self.slide(slide)).collect()
    }

    fn slide(&self, slide: &Slide) -> wire::Slide {
        let shapes = slide.shapes.iter().enumerate().map(|(at, shape)| {
            let pars = shape.text.iter().flatten();
            let paragraphs = pars.enumerate().map(|(index, par)| {
                let found = shown(par, &self.looks, &[], index);
                SlideParagraph {
                    text: found.text,
                    locked: found.locked,
                    runs: found.runs,
                    align: found.align,
                    level: found.list.map_or(0, |list| list.level),
                    list: found.list.map(|list| list.kind),
                }
            });
            wire::Shape {
                id: number(at),
                name: shape.name.clone(),
                kind: shape.kind,
                placeholder: shape.placeholder.clone(),
                geometry: shape.geometry,
                inherited: false,
                grouped: shape.grouped,
                fill: shape.fill.clone(),
                shade: None,
                image: None,
                line: shape.line.clone(),
                text: slide.text_of(at),
                paragraphs: paragraphs.collect(),
            }
        });
        wire::Slide {
            hidden: slide.hidden,
            layout: slide.layout,
            notes: slide.notes,
            background: slide.background.clone(),
            shapes: shapes.collect(),
        }
    }

    /// About how much memory it takes.
    pub fn weight(&self) -> usize {
        let shapes = self.slides.iter().flat_map(|slide| &slide.shapes);
        let each = shapes.map(|shape| {
            let letters = shape.text.iter().flatten().map(|par| par.units.len());
            size_of::<Shape>() + 128 + letters.sum::<usize>() * size_of::<Unit>()
        });
        each.sum::<usize>() + 4096
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slide_has_the_background_of_whoever_says_one() {
        let page = |id: &str, fill: Value| serde_json::json!({"objectId": id, "pageProperties": {"pageBackgroundFill": fill}});
        let red = serde_json::json!({"propertyState": "RENDERED",
            "solidFill": {"color": {"rgbColor": {"red": 1.0}}, "alpha": 1.0}});
        let named = serde_json::json!({"solidFill": {"color": {"themeColor": "BACKGROUND1"}}});
        let mut master = page("m", named);
        master["pageProperties"]["colorScheme"] = serde_json::json!({"colors": [
            {"type": "DARK1", "color": {}},
            {"type": "LIGHT1", "color": {"blue": 1.0}},
        ]});
        let layouts = [page("plain", Value::Null), page("red", red)];
        let slide = |id: &str, layout: &str| {
            let mut own = page(id, serde_json::json!({}));
            own["slideProperties"] =
                serde_json::json!({"layoutObjectId": layout, "masterObjectId": "m"});
            own
        };
        let deck = |layouts: &[Value]| {
            let raw = serde_json::json!({"masters": [master], "layouts": layouts,
                "slides": [slide("a", "plain"), slide("b", "red"), slide("c", "gone")]});
            read(raw.to_string().as_bytes()).unwrap()
        };
        let layouts = layouts.map(|mut layout| {
            // Google leaves out what isn't said.
            if layout["pageProperties"]["pageBackgroundFill"].is_null() {
                layout["pageProperties"] = serde_json::json!({});
            }
            layout
        });
        let colors = deck(&layouts).shown().into_iter().map(|slide| {
            let own = slide.background.and_then(|own| own.color);
            own.unwrap_or_default()
        });
        assert_eq!(colors.collect::<Vec<_>>(), ["0000ff", "ff0000", "0000ff"]);
    }

    fn geometry(x: i64, y: i64, width: i64, height: i64) -> Geometry {
        Geometry {
            x,
            y,
            width,
            height,
            ..Geometry::default()
        }
    }

    #[test]
    fn a_place_survives_the_way_there_and_back() {
        let extent = (3_000_000.0, 3_000_000.0);
        for (turn, sideways, down) in [
            (0, false, false),
            (0, true, false),
            (0, false, true),
            (2_700_000, false, false),
            (2_700_000, true, false),
            (18_900_000, false, true),
            (10_800_000, false, false),
        ] {
            let wanted = Geometry {
                rotation: turn,
                flip_horizontal: sideways,
                flip_vertical: down,
                ..geometry(914_400, -20_000, 4_000_000, 1_000_000)
            };
            let there = Affine::of(&wanted, extent).unwrap();
            assert_eq!(there.geometry(extent), Some(wanted));
        }
        // Flipped both ways is turned by half.
        let both = Geometry {
            flip_horizontal: true,
            flip_vertical: true,
            ..geometry(0, 0, 10, 20)
        };
        let found = Affine::of(&both, extent).unwrap().geometry(extent).unwrap();
        assert_eq!(
            (found.rotation, found.flip_horizontal, found.flip_vertical),
            (10_800_000, false, false)
        );
    }

    #[test]
    fn a_level_line_keeps_no_height_and_nothing_else_has_none() {
        let line = (1000.0, 0.0);
        let there = Affine::of(&geometry(5, 6, 2000, 0), line).unwrap();
        assert_eq!(there.geometry(line), Some(geometry(5, 6, 2000, 0)));
        assert!(Affine::of(&geometry(5, 6, 2000, 10), line).is_none());
        assert!(Affine::of(&geometry(5, 6, 0, 10), (10.0, 10.0)).is_none());
        let slanted = Affine {
            shear_x: 0.5,
            ..Affine::NONE
        };
        assert_eq!(slanted.geometry((10.0, 10.0)), None);
    }

    #[test]
    fn what_a_group_holds_is_where_it_is_on_the_slide() {
        let group = Affine {
            scale_x: 2.0,
            scale_y: 2.0,
            x: 100.0,
            ..Affine::NONE
        };
        let child = Affine {
            x: 10.0,
            y: 20.0,
            ..Affine::NONE
        };
        let found = group.around(&child).geometry((30.0, 40.0));
        assert_eq!(found, Some(geometry(120, 40, 60, 80)));
    }
}
