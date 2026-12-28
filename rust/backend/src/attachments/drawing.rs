//! Draws the SVG logos and profile pictures of 1.x, once, as PNG.
//!
//! Browsers showed them, and 2.0 serves no SVG, because one can hold a script. The file
//! comes from a person, so nothing in it is followed or loaded, and what would take too
//! much memory or time isn't drawn. Most of what this can't draw as a browser would isn't
//! drawn either. Words are: every font becomes DM Sans, and the report says so.
use resvg::{
    tiny_skia::{Pixmap, Transform},
    usvg::{
        self, FontResolver, Group, ImageHrefResolver, Options, Path, Tree,
        fontdb::{Database, ID, Source},
        roxmltree,
    },
};
use roxmltree::{Document, Node, NodeId, ParsingOptions};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Duration,
};
use tokio::sync::oneshot;

/// The longest side of a picture.
pub(super) const AVATAR: u32 = 512;
pub(super) const LOGO: u32 = 1024;

const MOST_BYTES: usize = 1024 * 1024;
/// Entities can make a small file large while it is read. Drawing programs use them for
/// the names of their formats only.
const MOST_WITH_ENTITIES: usize = 128 * 1024;
const MOST_NODES: u32 = 50_000;
const DEEPEST: usize = 32;
/// Bytes of a file in which everything is written out that it repeats.
const MOST_REPEATED: usize = 8 * 1024 * 1024;
/// What an element counts beside its values.
const ELEMENT: usize = 100;
/// And a letter, which becomes a shape of its own.
const LETTER: usize = 1000;
const MOST_PARTS: usize = 100_000;
/// In whole pictures: what is painted one after another, and what is held at once.
const MOST_PAINTED: f32 = 2000.0;
const MOST_HELD: f32 = 48.0;
/// The library cuts a canvas off at five times the picture in both directions.
const WIDEST: f32 = 5.0;
/// Reading a tree and drawing it both go down level by level.
const STACK: usize = 64 * 1024 * 1024;
const PATIENCE: Duration = Duration::from_secs(20);

/// The weights of the only font, lightest first. It has Latin letters.
const FONTS: [(u16, &[u8]); 4] = [
    (
        400,
        include_bytes!("../../../crates/ui-gpui/assets/fonts/dmsans-400.ttf"),
    ),
    (
        500,
        include_bytes!("../../../crates/ui-gpui/assets/fonts/dmsans-500.ttf"),
    ),
    (
        600,
        include_bytes!("../../../crates/ui-gpui/assets/fonts/dmsans-600.ttf"),
    ),
    (
        700,
        include_bytes!("../../../crates/ui-gpui/assets/fonts/dmsans-700.ttf"),
    ),
];

type Why = &'static str;

#[derive(Debug)]
pub(super) struct Drawing {
    pub png: Vec<u8>,
    /// It has words, in another font than before.
    pub replaced: bool,
}

/// What happened while words were set.
#[derive(Default)]
struct Words {
    any: AtomicBool,
    /// A letter that the font doesn't have. The library would draw a box.
    missing: AtomicBool,
}

/// One font for every name, in the nearest weight. Nothing is looked for on this machine.
fn fonts(words: &Arc<Words>) -> (Database, FontResolver<'static>) {
    let mut database = Database::new();
    let mut weights: Vec<(u16, ID)> = Vec::new();
    for (weight, bytes) in FONTS {
        let faces = database.load_font_source(Source::Binary(Arc::new(bytes)));
        weights.extend(faces.first().map(|face| (weight, *face)));
    }
    let (any, missing) = (words.clone(), words.clone());
    let resolver = FontResolver {
        select_font: Box::new(move |font: &usvg::Font, _: &mut Arc<Database>| {
            any.any.store(true, Relaxed);
            let nearest = weights
                .iter()
                .min_by_key(|(w, _)| w.abs_diff(font.weight()));
            nearest.map(|(_, face)| *face)
        }),
        // Asked only for a letter that the first one lacks.
        select_fallback: Box::new(move |_: char, _: &[ID], _: &mut Arc<Database>| {
            missing.missing.store(true, Relaxed);
            None
        }),
    };
    (database, resolver)
}

/// Whether this is meant to be an SVG, whatever its type says.
pub(super) fn looks_like_svg(bytes: &[u8]) -> bool {
    let start = &bytes[..bytes.len().min(4096)];
    let text = String::from_utf8_lossy(start);
    let text = text.trim_start_matches('\u{feff}').trim_start();
    text.starts_with('<') && text.contains("<svg")
}

/// Draws away from everything else, so that a damaged file can end nothing but this.
pub(super) async fn drawn(svg: Vec<u8>, longest: u32) -> Result<Drawing, Why> {
    let (send, receive) = oneshot::channel();
    let work = move || {
        let drawn = std::panic::catch_unwind(|| draw(&svg, longest));
        // Nobody waits any more if it took too long.
        drop(send.send(drawn.unwrap_or(Err("it is damaged"))));
    };
    let thread = std::thread::Builder::new().stack_size(STACK).spawn(work);
    if thread.is_err() {
        return Err("there was no room to draw it");
    }
    match tokio::time::timeout(PATIENCE, receive).await {
        Ok(Ok(drawn)) => drawn,
        _ => Err("it takes too long to draw"),
    }
}

fn draw(svg: &[u8], longest: u32) -> Result<Drawing, Why> {
    let text = std::str::from_utf8(svg).map_err(|_| "it isn't text")?;
    let entities = text.contains("<!ENTITY");
    if text.len() > MOST_BYTES || (entities && text.len() > MOST_WITH_ENTITIES) {
        return Err("it is too large");
    }
    let reading = ParsingOptions {
        allow_dtd: true,
        nodes_limit: MOST_NODES,
        ..ParsingOptions::default()
    };
    let document =
        Document::parse_with_options(text, reading).map_err(|_| "it is damaged or too large")?;
    check(&document)?;
    let words = Arc::new(Words::default());
    let (fontdb, font_resolver) = fonts(&words);
    let options = Options {
        fontdb: Arc::new(fontdb),
        font_resolver,
        // Neither files nor what is packed into the text. `check` has refused both.
        image_href_resolver: ImageHrefResolver {
            resolve_data: Box::new(|_: &str, _: Arc<Vec<u8>>, _: &Options| None),
            resolve_string: Box::new(|_: &str, _: &Options| None),
        },
        ..Options::default()
    };
    let tree = Tree::from_xmltree(&document, &options).map_err(|_| "it is damaged")?;
    if words.missing.load(Relaxed) {
        return Err("it has letters that the replacement font doesn't have");
    }
    let (width, height) = (tree.size().width(), tree.size().height());
    let scale = longest as f32 / width.max(height);
    if !scale.is_finite() || scale <= 0.0 {
        return Err("it has no size");
    }
    let mut work = Work {
        scale,
        longest: longest as f32,
        parts: 0,
        painted: 0.0,
    };
    work.group(tree.root(), 0.0, Place::Page)?;
    let side = |length: f32| ((length * scale).round() as u32).clamp(1, longest);
    let mut canvas = Pixmap::new(side(width), side(height)).ok_or("it has no size")?;
    let fit = Transform::from_scale(
        canvas.width() as f32 / width,
        canvas.height() as f32 / height,
    );
    resvg::render(&tree, fit, &mut canvas.as_mut());
    if canvas.pixels().iter().all(|pixel| pixel.alpha() == 0) {
        return Err("nothing in it can be drawn");
    }
    let png = canvas.encode_png().map_err(|_| "it couldn't be stored")?;
    let replaced = words.any.load(Relaxed);
    Ok(Drawing { png, replaced })
}

const REPEATS: Why = "it repeats too much";

/// Refuses what would look different here, and what could take too much to draw.
fn check(document: &Document) -> Result<(), Why> {
    let mut ids = HashMap::new();
    let mut styles = String::new();
    for node in document.descendants().filter(Node::is_element) {
        // With itself and the document.
        if node.ancestors().take(DEEPEST + 3).count() > DEEPEST + 2 {
            return Err("its parts are nested too deeply");
        }
        if let Some(id) = node.attribute("id") {
            // Whichever of two is meant, only one of them would be counted.
            if id.contains(ENDS) || ids.insert(id, node).is_some() {
                return Err("its names are unusual");
            }
        }
        match node.tag_name().name() {
            "image" | "feImage" => return Err("it has another picture in it"),
            // Drawing programs put their own data there, for themselves only.
            "foreignObject" if node.has_attribute("requiredExtensions") => {}
            "foreignObject" | "marker" | "pattern" => return Err("it has parts that aren't drawn"),
            "feTurbulence" | "feMorphology" | "feConvolveMatrix" => {
                return Err("it has an effect that isn't drawn");
            }
            "style" => styles.extend(node.descendants().filter_map(|part| part.text())),
            _ => {}
        }
    }
    // These are written out again for everything that names them. A style sheet can name
    // them for any element, which nobody can count here.
    let named = |id: &str| styles.contains(&format!("#{id}"));
    let own = |node: &Node| match node.tag_name().name() {
        "mask" => true,
        "clipPath" => node.attribute("clipPathUnits") == Some("objectBoundingBox"),
        _ => false,
    };
    if ids.iter().any(|(id, node)| own(node) && named(id)) {
        return Err("its style sheet has masks");
    }
    weight(document.root(), &ids, &mut HashMap::new(), 0).map(drop)
}

/// What can end the name of another part.
const ENDS: [char; 9] = [')', '\'', '"', ' ', ';', '#', '\t', '\n', '\r'];

/// The size of this element with everything that it repeats.
fn weight<'a, 'input>(
    node: Node<'a, 'input>,
    ids: &HashMap<&'a str, Node<'a, 'input>>,
    known: &mut HashMap<NodeId, usize>,
    level: usize,
) -> Result<usize, Why> {
    if let Some(known) = known.get(&node.id()) {
        return Ok(*known);
    }
    if level > DEEPEST {
        return Err("it repeats itself");
    }
    let mut sum = 0usize;
    for part in node.descendants().filter(Node::is_element) {
        sum += ELEMENT;
        if part.tag_name().name() == "text" {
            let texts = part.descendants().filter(Node::is_text);
            let letters = texts.filter_map(|text| text.text()).map(str::len);
            sum = sum.saturating_add(letters.sum::<usize>().saturating_mul(LETTER));
        }
        for attribute in part.attributes() {
            let value = attribute.value();
            sum += value.len();
            // In `href="#a"`, `url(#a)` and `url('#a')`. A colour is no name, or a harmless one.
            for name in value.split('#').skip(1) {
                let name = name.split(ENDS).next().unwrap_or_default();
                if let Some(target) = ids.get(name) {
                    sum = sum.saturating_add(weight(*target, ids, known, level + 1)?);
                }
            }
        }
        if sum > MOST_REPEATED {
            return Err(REPEATS);
        }
    }
    known.insert(node.id(), sum);
    Ok(sum)
}

/// Where a part is drawn, which says how large its canvas is.
#[derive(Clone, Copy)]
enum Place {
    Page,
    /// All canvases of a clip are as large as what it cuts, in whole pictures.
    Clip(f32),
    /// Its own measures say little about its size in the picture.
    Mask,
}

/// Adds up what drawing would take, before any of it is drawn.
struct Work {
    scale: f32,
    longest: f32,
    parts: usize,
    painted: f32,
}

impl Work {
    fn take(&mut self, painted: f32, held: f32) -> Result<(), Why> {
        self.parts += 1;
        self.painted += painted;
        if self.parts > MOST_PARTS || self.painted > MOST_PAINTED || held > MOST_HELD {
            return Err("it takes too much to draw");
        }
        Ok(())
    }

    /// In whole pictures.
    fn share(&self, width: f32, height: f32, place: Place) -> f32 {
        // The library adds two pixels on each side.
        let side = |length: f32| ((length * self.scale + 4.0) / self.longest).min(WIDEST);
        match place {
            Place::Page => side(width) * side(height),
            Place::Clip(share) => share,
            Place::Mask => WIDEST * WIDEST,
        }
    }

    /// `held` is what the groups around it hold.
    fn group(&mut self, group: &Group, held: f32, place: Place) -> Result<(), Why> {
        let mut held = held;
        self.take(0.0, held)?;
        if group.should_isolate() {
            let bounds = group.abs_layer_bounding_box();
            let share = self.share(bounds.width(), bounds.height(), place);
            let effects = group.filters().iter().map(|one| one.primitives().len());
            let own = share * (1 + effects.sum::<usize>()) as f32;
            held += own;
            // Cleared, painted, changed and put on the one below.
            self.take(own * 4.0, held)?;
            let mut clips = held;
            let mut clip = group.clip_path();
            while let Some(one) = clip {
                clips += share;
                self.take(share * 4.0, clips)?;
                self.group(one.root(), clips, Place::Clip(share))?;
                clip = one.clip_path();
            }
            let mut masks = held;
            let mut mask = group.mask();
            while let Some(one) = mask {
                masks += share * 2.0;
                self.take(share * 8.0, masks)?;
                self.group(one.root(), masks, Place::Mask)?;
                mask = one.mask();
            }
        }
        for node in group.children() {
            match node {
                usvg::Node::Group(group) => self.group(group, held, place)?,
                usvg::Node::Path(path) => self.path(path, held, place)?,
                usvg::Node::Text(text) => self.group(text.flattened(), held, place)?,
                usvg::Node::Image(_) => return Err("it has another picture in it"),
            }
        }
        Ok(())
    }

    fn path(&mut self, path: &Path, held: f32, place: Place) -> Result<(), Why> {
        let bounds = path.abs_stroke_bounding_box();
        let share = match place {
            Place::Mask => 1.0,
            _ => self.share(bounds.width(), bounds.height(), place).min(1.0),
        };
        // A thousand lines take about as long as a whole picture.
        let mut lines = path.data().len() as f32;
        if let Some(dashes) = path.stroke().and_then(|stroke| stroke.dasharray()) {
            let around = path.data().bounds();
            let length = lines * 3.0 * (around.width() + around.height());
            lines += length / dashes.iter().sum::<f32>().max(f32::MIN_POSITIVE);
        }
        self.take(share + lines / 1000.0, held)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn svg(attributes: &str, inside: &str) -> String {
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" {attributes}>{inside}</svg>"#)
    }

    /// Width, height and the pixels of a drawn picture.
    fn seen(text: &str, longest: u32) -> Pixmap {
        let drawing = draw(text.as_bytes(), longest).unwrap();
        assert_eq!(drawing.replaced, text.contains("<text"));
        Pixmap::decode_png(&drawing.png).unwrap()
    }

    #[test]
    fn it_keeps_its_shape_and_shows_through_where_nothing_is() {
        let half = r##"<rect width="10" height="10" fill="#f00"/>"##;
        let logo = seen(&svg(r#"viewBox="0 0 20 10""#, half), LOGO);
        assert_eq!((logo.width(), logo.height()), (1024, 512));
        let (left, right) = (logo.pixel(100, 256).unwrap(), logo.pixel(900, 256).unwrap());
        assert_eq!((left.red(), left.green(), left.alpha()), (255, 0, 255));
        assert_eq!(right.alpha(), 0);
        let tall = seen(&svg(r#"width="1" height="4000""#, half), AVATAR);
        assert_eq!((tall.width(), tall.height()), (1, 512));
    }

    #[test]
    fn what_drawing_programs_write_is_drawn() {
        let text = r##"<?xml version="1.0" encoding="utf-8"?>
            <!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/x.dtd" [
                <!ENTITY ns_svg "http://www.w3.org/2000/svg">]>
            <svg xmlns="&ns_svg;" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 8 8">
              <style>.a{fill:#0a0}</style><title>Mark</title>
              <defs><linearGradient id="g"><stop stop-color="red"/></linearGradient>
                <path id="p" class="a" d="M0 0h4v4H0z"/></defs>
              <use xlink:href="#p"/><use href="#p" x="4" y="4" opacity=".5"/>
              <circle cx="6" cy="2" r="1" fill="url(#g)"/></svg>"##;
        let mark = seen(text, 80);
        let green = mark.pixel(20, 20).unwrap();
        assert_eq!((green.red(), green.green()), (0, 170));
        assert_eq!(mark.pixel(60, 20).unwrap().red(), 255);

        let text = r##"<switch><foreignObject requiredExtensions="x"/><g>
              <clipPath id="c"><rect width="4" height="8"/></clipPath>
              <mask id="m"><rect width="8" height="4" fill="#fff"/></mask>
              <filter id="f"><feGaussianBlur stdDeviation=".01"/></filter>
              <g clip-path="url(#c)" filter="url(#f)">
                <rect width="8" height="8" mask="url(#m)"/></g>
            </g></switch>"##;
        let cut = seen(&svg(r#"viewBox="0 0 8 8""#, text), 80);
        assert!(cut.pixel(20, 20).unwrap().alpha() > 250);
        assert_eq!(cut.pixel(60, 20).unwrap().alpha(), 0);
        assert_eq!(cut.pixel(20, 60).unwrap().alpha(), 0);
    }

    #[test]
    fn words_are_set_in_our_font_whatever_theirs_was() {
        let ink = |picture: &Pixmap| -> usize {
            let pixels = picture.pixels().iter();
            pixels.map(|pixel| usize::from(pixel.alpha())).sum()
        };
        let set = |style: &str| {
            let text = format!(r#"<text x="2" y="15" font-size="14" {style}>Grüße</text>"#);
            seen(&svg(r#"viewBox="0 0 60 20""#, &text), 600)
        };
        let plain = set("");
        assert!(ink(&plain) > 0);
        // Another name changes nothing, and a heavier one is heavier.
        let named = set(r#"font-family="Missing Sans, monospace" font-style="italic""#);
        assert_eq!(plain.data(), named.data());
        let medium = set(r#"font-weight="500""#);
        let black = set(r#"font-weight="900""#);
        assert!(ink(&plain) < ink(&medium) && ink(&medium) < ink(&black));
    }

    #[test]
    fn what_would_look_different_or_cost_too_much_is_refused() {
        let deep = format!("{}<rect/>{}", "<g>".repeat(500), "</g>".repeat(500));
        // Ten times ten times ten, and so on.
        let mut bomb = String::from(r#"<g id="a0"><rect width="1" height="1"/></g>"#);
        for level in 1..12 {
            let uses = format!(r##"<use href="#a{}"/>"##, level - 1).repeat(10);
            bomb.push_str(&format!(r#"<g id="a{level}">{uses}</g>"#));
        }
        // Each needs a canvas of its own while the ones inside are drawn.
        let (open, close) = (r#"<g opacity=".9">"#, "</g>");
        let huge = r#"<rect x="-99" y="-99" width="999" height="999"/>"#;
        let layers = format!("{}{huge}{}", open.repeat(20), close.repeat(20));
        // Each is written out again for each of the ten parts of the next one.
        let mut masks = String::from(r#"<mask id="m0"><rect width="1" height="1"/></mask>"#);
        for level in 1..12 {
            let part = r##"<rect width="1" height="1" mask="url( '#m{}' )"/>"##;
            let parts = part.replace("{}", &(level - 1).to_string()).repeat(10);
            masks.push_str(&format!(r#"<mask id="m{level}">{parts}</mask>"#));
        }
        let letters = format!(r#"<text y="6">{}</text>"#, "a".repeat(20_000));
        let many = "<rect/>".repeat(60_000);
        for inside in [
            // No font for these: Cyrillic, Chinese, and a symbol of an icon font.
            "<text y=\"6\">Хребет</text>",
            "<text y=\"6\">Ridge 山脊</text>",
            "<text y=\"6\">\u{e001}</text>",
            letters.as_str(),
            r#"<image href="/etc/passwd"/>"#,
            r#"<image href="data:image/png;base64,AAAA"/>"#,
            r#"<image href="http://example.test/a.png"/>"#,
            "<foreignObject/>",
            r##"<g id="a"><use href="#b"/></g><g id="b"><use href="#a"/></g>"##,
            // What a browser draws for each corner, each line or each point.
            r#"<marker id="m"/>"#,
            r#"<filter id="f"><feTurbulence numOctaves="999999999"/></filter>"#,
            r#"<filter id="f"><feMorphology radius="99999"/></filter>"#,
            r#"<path d="M0 0H1e6" stroke="red" stroke-dasharray="1e-6"/>"#,
            r##"<style>rect{mask:url(#m)}</style><mask id="m"><rect/></mask>"##,
            r##"<g id="a)"><rect/></g><use href="#a)"/>"##,
            r##"<g id="a"/><g id="a"><rect/></g>"##,
            deep.as_str(),
            layers.as_str(),
            masks.as_str(),
            bomb.as_str(),
            many.as_str(),
            "",
            "<rect",
        ] {
            let text = svg(r#"viewBox="0 0 8 8""#, inside);
            assert!(draw(text.as_bytes(), AVATAR).is_err(), "{inside:.60}");
        }
        let entities = r#"<!DOCTYPE svg [<!ENTITY a "aaaaaaaaaa"><!ENTITY b "&a;&a;&a;&a;&a;">
            <!ENTITY c "&b;&b;&b;&b;&b;"><!ENTITY d "&c;&c;&c;&c;&c;"><!ENTITY e "&d;&d;&d;&d;&d;">
            ]>"#;
        let laughs = format!("{entities}{}", svg("", "<g>&e;</g>"));
        for text in [laughs.as_str(), "", "\0", "<svg", "<html/>", "<svg/>"] {
            assert!(draw(text.as_bytes(), AVATAR).is_err(), "{text:.40}");
        }
        assert!(draw(&[0xff, 0xfe, 0x3c], AVATAR).is_err());
        let zero = svg(r#"width="0" height="5""#, "<rect/>");
        assert!(draw(zero.as_bytes(), AVATAR).is_err());
        // Nothing outside is asked for, and the rest is drawn.
        let link = r##"<use href="http://example.test/a.svg#x"/><rect width="8" height="8"/>"##;
        assert!(draw(svg(r#"viewBox="0 0 8 8""#, link).as_bytes(), AVATAR).is_ok());
    }

    #[tokio::test]
    async fn a_picture_is_known_by_how_it_starts() {
        assert!(looks_like_svg(
            "\u{feff}\n<?xml version='1.0'?>\n<svg/>".as_bytes()
        ));
        for other in [&b"\x89PNG<svg"[..], b"<html>", b"", b"text <svg/>"] {
            assert!(!looks_like_svg(other));
        }
        let text = svg(r#"viewBox="0 0 1 1""#, r#"<rect width="1" height="1"/>"#);
        assert!(drawn(text.into_bytes(), AVATAR).await.is_ok());
    }
}
