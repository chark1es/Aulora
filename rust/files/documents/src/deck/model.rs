//! Reads the slides into shapes. Colours are told where the file writes them
//! out; one that comes from the theme is left to the renderer.

use super::design::{self, Background, Design, Image};
use crate::{
    Align, ListKind, Refusal, TextFormat, TextRun,
    parts::{Link, Parts},
    slides::{self, Found},
    text::{Locked, Runs},
    xml::{Ns, Xml},
};
use serde::{Deserialize, Serialize};

/// In EMU, of which an inch has 914,400, from the slide's top left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Geometry {
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
    /// Clockwise, in 60,000ths of a degree.
    #[serde(default)]
    pub rotation: i64,
    #[serde(default)]
    pub flip_horizontal: bool,
    #[serde(default)]
    pub flip_vertical: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "paint", rename_all = "snake_case")]
pub enum Paint {
    None,
    /// Six hexadecimal digits, red first.
    Solid {
        color: String,
    },
}

/// None says nothing about a property.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Line {
    pub paint: Option<Paint>,
    /// In EMU: a point has 12,700.
    pub width: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ShapeKind {
    Shape,
    Picture,
    Connector,
    Table,
    /// A chart, a diagram or an embedded object.
    Frame,
    Group,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SlideParagraph {
    pub text: String,
    pub locked: Vec<Locked>,
    pub runs: Vec<TextRun>,
    pub align: Option<Align>,
    pub level: u8,
    /// Its own bullet or number; None leaves that to the layout.
    pub list: Option<ListKind>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ShapeModel {
    pub id: u32,
    pub name: String,
    pub kind: ShapeKind,
    /// What kind of placeholder it is, such as `title` or `body`.
    pub placeholder: Option<String>,
    pub geometry: Option<Geometry>,
    /// The geometry comes from the layout or the master.
    pub inherited: bool,
    /// It is part of a group, whose own units its geometry is in.
    pub grouped: bool,
    pub fill: Option<Paint>,
    /// The colour it has by its design, if `fill` can't say it. Of a gradient the first one.
    pub shade: Option<String>,
    /// What a picture shows, or a shape that is filled with one.
    pub image: Option<Image>,
    pub line: Line,
    /// Its place among the shapes that hold text.
    pub text: Option<usize>,
    pub paragraphs: Vec<SlideParagraph>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SlideModel {
    pub hidden: bool,
    /// Its layout's place in [`DeckModel::layouts`].
    pub layout: Option<usize>,
    pub notes: bool,
    /// Its own, or that of its layout or its master.
    pub background: Option<Background>,
    /// From back to front. A group stands before what it holds.
    pub shapes: Vec<ShapeModel>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LayoutModel {
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeckModel {
    pub width: i64,
    pub height: i64,
    pub slides: Vec<SlideModel>,
    pub layouts: Vec<LayoutModel>,
}

impl DeckModel {
    /// Whether a reading is this. What a layout put on the slide `fresh` isn't
    /// written down here: it must be from that layout and hold no text.
    pub(crate) fn matches(&self, mut found: Self, fresh: Option<usize>) -> bool {
        let Some(fresh) = fresh else {
            return found == *self;
        };
        let mut wanted = self.clone();
        if fresh >= wanted.slides.len() || wanted.slides.len() != found.slides.len() {
            return false;
        }
        let (wanted_slide, slide) = (wanted.slides.remove(fresh), found.slides.remove(fresh));
        let mut paragraphs = slide.shapes.iter().flat_map(|s| &s.paragraphs);
        slide.layout == wanted_slide.layout
            && paragraphs.all(|p| p.text.is_empty())
            && found == wanted
    }
}

pub(crate) fn number<T: std::str::FromStr>(xml: &Xml, node: usize, name: &str) -> Option<T> {
    xml.attribute(node, name)?.parse().ok()
}

fn yes(xml: &Xml, node: usize, name: &str) -> bool {
    matches!(xml.attribute(node, name), Some("1" | "true"))
}

/// A solid colour written out, or no paint at all.
pub(crate) fn paint(xml: &Xml, holder: usize) -> Option<Paint> {
    if xml.child(holder, Ns::Drawing, "noFill").is_some() {
        return Some(Paint::None);
    }
    let color = xml.path(holder, Ns::Drawing, &["solidFill", "srgbClr"])?;
    // A tint of it would be another colour.
    let plain = xml.nodes[color].children.is_empty();
    let value = xml.attribute(color, "val").filter(|_| plain)?;
    Some(Paint::Solid {
        color: value.to_ascii_uppercase(),
    })
}

pub(crate) fn text_format(xml: &Xml, props: Option<usize>) -> TextFormat {
    let Some(props) = props else {
        return TextFormat::default();
    };
    let marked = |name: &str, none: &str| xml.attribute(props, name).map(|v| v != none);
    let on = |name: &str| xml.attribute(props, name).map(|_| yes(xml, props, name));
    let color = match paint(xml, props) {
        Some(Paint::Solid { color }) => Some(color),
        _ => None,
    };
    let latin = xml.child(props, Ns::Drawing, "latin");
    TextFormat {
        bold: on("b"),
        italic: on("i"),
        underline: marked("u", "none"),
        strike: marked("strike", "noStrike"),
        // Hundredths of a point here, half points there.
        size: number::<u32>(xml, props, "sz").map(|s| s / 50),
        color,
        font: latin.and_then(|l| xml.attribute(l, "typeface").map(str::to_owned)),
    }
}

fn text_runs(xml: &Xml, runs: &Runs) -> Vec<TextRun> {
    let mut found: Vec<TextRun> = Vec::new();
    for (item, (start, end)) in runs.0.iter().zip(runs.spans()) {
        let run = item.place.map(|p| p.0);
        let format = text_format(xml, run.and_then(|r| xml.child(r, Ns::Drawing, "rPr")));
        match found.last_mut().filter(|last| last.format == format) {
            Some(last) => last.end = end,
            None if start < end => found.push(TextRun { start, end, format }),
            None => {}
        }
    }
    found
}

fn paragraph(xml: &Xml, node: usize, runs: &Runs) -> SlideParagraph {
    let props = xml.child(node, Ns::Drawing, "pPr");
    let align = match props.and_then(|p| xml.attribute(p, "algn")) {
        Some("l") => Some(Align::Left),
        Some("ctr") => Some(Align::Center),
        Some("r") => Some(Align::Right),
        Some("just") => Some(Align::Justify),
        _ => None,
    };
    let has = |name: &str| props.is_some_and(|p| xml.child(p, Ns::Drawing, name).is_some());
    let list = if has("buAutoNum") {
        Some(ListKind::Number)
    } else {
        (has("buChar") || has("buBlip")).then_some(ListKind::Bullet)
    };
    let shown = runs.paragraph();
    SlideParagraph {
        text: shown.text,
        locked: shown.locked,
        runs: text_runs(xml, runs),
        align,
        level: props.and_then(|p| number(xml, p, "lvl")).unwrap_or(0),
        list,
    }
}

/// How a shape's element is taken apart.
pub(crate) struct Anatomy {
    pub kind: ShapeKind,
    /// The element naming it, and the one holding its look.
    pub naming: &'static str,
    pub look: &'static str,
}

pub(crate) fn anatomy(xml: &Xml, node: usize) -> Option<Anatomy> {
    let element = &xml.nodes[node];
    if element.ns != Ns::Slide {
        return None;
    }
    let (kind, naming, look) = match element.local() {
        "sp" => (ShapeKind::Shape, "nvSpPr", "spPr"),
        "pic" => (ShapeKind::Picture, "nvPicPr", "spPr"),
        "cxnSp" => (ShapeKind::Connector, "nvCxnSpPr", "spPr"),
        "grpSp" => (ShapeKind::Group, "nvGrpSpPr", "grpSpPr"),
        "graphicFrame" => {
            let data = xml.path(node, Ns::Drawing, &["graphic", "graphicData", "tbl"]);
            let kind = data.map_or(ShapeKind::Frame, |_| ShapeKind::Table);
            (kind, "nvGraphicFramePr", "")
        }
        _ => return None,
    };
    Some(Anatomy { kind, naming, look })
}

/// The element that says where a shape is.
pub(crate) fn placed(xml: &Xml, node: usize, anatomy: &Anatomy) -> Option<usize> {
    if anatomy.look.is_empty() {
        return xml.child(node, Ns::Slide, "xfrm");
    }
    let look = xml.child(node, Ns::Slide, anatomy.look)?;
    xml.child(look, Ns::Drawing, "xfrm")
}

fn geometry(xml: &Xml, xfrm: usize) -> Option<Geometry> {
    let (from, size) = (
        xml.child(xfrm, Ns::Drawing, "off")?,
        xml.child(xfrm, Ns::Drawing, "ext")?,
    );
    Some(Geometry {
        x: number(xml, from, "x")?,
        y: number(xml, from, "y")?,
        width: number(xml, size, "cx")?,
        height: number(xml, size, "cy")?,
        rotation: number(xml, xfrm, "rot").unwrap_or(0),
        flip_horizontal: yes(xml, xfrm, "flipH"),
        flip_vertical: yes(xml, xfrm, "flipV"),
    })
}

/// A placeholder: its type and index, and where it is.
#[derive(Clone)]
pub(crate) struct Placeholder {
    pub kind: String,
    pub index: String,
    pub name: String,
    /// Further attributes, as written.
    pub written: String,
    pub geometry: Option<Geometry>,
}

/// The shapes of a tree in document order, each with whether a group holds it.
pub(crate) fn listed(xml: &Xml) -> Vec<(usize, bool)> {
    let Some(tree) = xml.path(0, Ns::Slide, &["cSld", "spTree"]) else {
        return Vec::new();
    };
    let own = |node: usize, inside: bool| {
        let children = xml.nodes[node].children.iter().rev();
        children.map(move |&n| (n, inside)).collect::<Vec<_>>()
    };
    let (mut open, mut found) = (own(tree, false), Vec::new());
    while let Some((node, inside)) = open.pop() {
        let Some(anatomy) = anatomy(xml, node) else {
            continue;
        };
        found.push((node, inside));
        if anatomy.kind == ShapeKind::Group {
            open.extend(own(node, true));
        }
    }
    found
}

fn placeholder(xml: &Xml, node: usize, anatomy: &Anatomy) -> Option<(String, String, String)> {
    let naming = xml.child(node, Ns::Slide, anatomy.naming)?;
    let ph = xml.path(naming, Ns::Slide, &["nvPr", "ph"])?;
    let value = |name: &str, default: &str| xml.attribute(ph, name).unwrap_or(default).to_owned();
    // Others may have a prefix the new slide doesn't know.
    let known = ["type", "idx", "orient", "sz", "hasCustomPrompt"];
    let written = xml.nodes[ph].attributes.iter();
    let written = written.filter(|a| known.iter().any(|name| a.plain(name)));
    let written = written.map(|a| &xml.source[a.span.clone()]).collect();
    Some((value("type", "obj"), value("idx", "0"), written))
}

pub(crate) fn placeholders(xml: &Xml) -> Vec<Placeholder> {
    let each = listed(xml).into_iter().filter_map(|(node, _)| {
        let anatomy = anatomy(xml, node)?;
        let (kind, index, written) = placeholder(xml, node, &anatomy)?;
        Some(Placeholder {
            kind,
            index,
            written,
            name: slides::named(xml, node, anatomy.naming).0,
            geometry: placed(xml, node, &anatomy).and_then(|x| geometry(xml, x)),
        })
    });
    each.collect()
}

/// A layout: its part, its name, and its placeholders with where the master
/// puts those it says nothing of.
pub(crate) struct Layout {
    pub part: usize,
    pub name: String,
    pub placeholders: Vec<Placeholder>,
}

/// Titles and bodies go by several names.
fn family(kind: &str) -> &str {
    match kind {
        "ctrTitle" => "title",
        "subTitle" | "obj" => "body",
        other => other,
    }
}

pub(crate) fn layouts(parts: &Parts, main: usize) -> Result<Vec<Layout>, Refusal> {
    let mut found: Vec<Layout> = Vec::new();
    let masters = parts.links(&parts.name(main))?.into_iter();
    for master in masters.filter(|l| l.kind == "slideMaster") {
        let Some(part) = master.target.as_deref().and_then(|t| parts.find(t)) else {
            continue;
        };
        let source = parts.text(part)?;
        let xml = Xml::parse(&source, parts)?;
        let above = placeholders(&xml);
        let links = parts.links(&parts.name(part))?;
        for link in links.iter().filter(|l| l.kind == "slideLayout") {
            let Some(part) = link.target.as_deref().and_then(|t| parts.find(t)) else {
                continue;
            };
            // One listed twice is still one.
            if found.iter().any(|l| l.part == part) {
                continue;
            }
            let source = parts.text(part)?;
            let xml = Xml::parse(&source, parts)?;
            let mut own = placeholders(&xml);
            for one in &mut own {
                let same = |p: &&Placeholder| family(&p.kind) == family(&one.kind);
                let from = above.iter().find(same).and_then(|p| p.geometry);
                one.geometry = one.geometry.or(from);
            }
            let title = xml.child(0, Ns::Slide, "cSld");
            let name = title.and_then(|c| xml.attribute(c, "name"));
            found.push(Layout {
                part,
                name: name.unwrap_or_default().to_owned(),
                placeholders: own,
            });
        }
    }
    Ok(found)
}

/// What all shapes of a slide are read with.
struct Around<'a> {
    parts: &'a Parts<'a>,
    links: &'a [Link],
    texts: &'a [Found],
    layout: Option<&'a Layout>,
    design: &'a Design,
}

fn shape(xml: &Xml, (node, grouped): (usize, bool), around: &Around) -> Option<ShapeModel> {
    let Around { texts, layout, .. } = *around;
    let anatomy = anatomy(xml, node)?;
    let naming = xml.child(node, Ns::Slide, anatomy.naming)?;
    let id = number(xml, xml.child(naming, Ns::Slide, "cNvPr")?, "id")?;
    let holder = placeholder(xml, node, &anatomy);
    let own = placed(xml, node, &anatomy).and_then(|x| geometry(xml, x));
    let from = holder.as_ref().and_then(|(kind, index, _)| {
        let mut listed = layout?.placeholders.iter();
        let same = |p: &&Placeholder| p.index == *index && family(&p.kind) == family(kind);
        listed.find(same)?.geometry
    });
    let look = xml.child(node, Ns::Slide, anatomy.look);
    let line = look.and_then(|l| xml.child(l, Ns::Drawing, "ln"));
    let text = texts.iter().position(|t| t.node == node);
    let paragraphs = text.map(|at| {
        let found = &texts[at];
        let each = found.nodes.iter().zip(&found.paragraphs);
        each.map(|(&node, runs)| paragraph(xml, node, runs))
            .collect()
    });
    let fill = look.and_then(|l| paint(xml, l));
    let shade = match &fill {
        None => look.and_then(|l| around.design.shade(xml, node, l)),
        Some(_) => None,
    };
    let shown = match anatomy.kind {
        ShapeKind::Picture => xml.child(node, Ns::Slide, "blipFill"),
        _ => look.and_then(|l| xml.child(l, Ns::Drawing, "blipFill")),
    };
    Some(ShapeModel {
        id,
        name: slides::named(xml, node, anatomy.naming).0,
        kind: anatomy.kind,
        placeholder: holder.map(|h| h.0),
        geometry: own.or(from),
        inherited: own.is_none() && from.is_some(),
        grouped,
        fill,
        shade,
        image: shown.and_then(|f| design::image(around.parts, around.links, xml, f)),
        line: Line {
            paint: line.and_then(|l| paint(xml, l)),
            width: line.and_then(|l| number(xml, l, "w")),
        },
        text,
        paragraphs: paragraphs.unwrap_or_default(),
    })
}

pub(crate) fn read(parts: &Parts, main: usize) -> Result<DeckModel, Refusal> {
    let layouts = layouts(parts, main)?;
    let source = parts.text(main)?;
    let xml = Xml::parse(&source, parts)?;
    let size = xml.child(0, Ns::Slide, "sldSz");
    let side = |name| size.and_then(|s| number(&xml, s, name)).unwrap_or(0);
    // Read once for each layout that a slide has.
    let mut designs: Vec<Option<Design>> = vec![None; layouts.len()];
    let mut slides = Vec::new();
    for part in slides::order(parts, main)?.0 {
        let source = parts.text(part)?;
        let xml = Xml::parse(&source, parts)?;
        let links = parts.links(&parts.name(part))?;
        let mut target = links.iter().filter(|l| l.kind == "slideLayout");
        let target = target.find_map(|l| parts.find(l.target.as_deref()?));
        let layout = target.and_then(|t| layouts.iter().position(|l| l.part == t));
        let texts = slides::shapes(&xml)?;
        let shapes = listed(&xml).into_iter();
        let within = layout.map(|l| &layouts[l]);
        let from = match layout {
            Some(at) => designs[at]
                .get_or_insert_with(|| design::of_layout(parts, layouts[at].part))
                .clone(),
            None => Design::default(),
        };
        let design = from.of_slide(parts, part, &xml);
        let around = Around {
            parts,
            links: &links,
            texts: &texts,
            layout: within,
            design: &design,
        };
        slides.push(SlideModel {
            hidden: matches!(xml.attribute(0, "show"), Some("0" | "false")),
            layout,
            notes: links.iter().any(|l| l.kind == "notesSlide"),
            shapes: shapes.filter_map(|s| shape(&xml, s, &around)).collect(),
            background: design.background(),
        });
    }
    let names = layouts.into_iter().map(|l| LayoutModel { name: l.name });
    Ok(DeckModel {
        width: side("cx"),
        height: side("cy"),
        slides,
        layouts: names.collect(),
    })
}
