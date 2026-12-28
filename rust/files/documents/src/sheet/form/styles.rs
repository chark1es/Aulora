//! The styles part: a cell names a format by number, so one that isn't there
//! yet is added at the end and no other cell changes.

use super::model::{BUILT_IN, CellFormat, Horizontal, formats, listed, number};
use crate::{
    Refusal,
    draft::{Draft, append, prepend},
    xml::{Ns, Splices, Xml, escape, writable},
};
use std::collections::{BTreeMap, BTreeSet};

const UNREADABLE: Refusal = Refusal("the workbook's formats are unreadable");
// What names a number that isn't there means nothing yet. A new item would take that
// number, and change the look of cells nobody asked about.
const NO_LOOK: Refusal = Refusal("the workbook's formats name a font or fill that isn't there");
const NO_FORMAT: Refusal = Refusal("a cell in the workbook names a format that isn't there");
/// Excel holds no more.
const MOST: usize = 64_000;

fn sound(format: &CellFormat) -> Result<(), Refusal> {
    let hex = |c: &String| c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit());
    let fill = format.fill.iter().filter(|f| !f.is_empty());
    if !format.color.iter().chain(fill).all(hex) {
        return Err(Refusal("the colour isn't six hexadecimal digits"));
    }
    if !format.size.iter().all(|s| (1.0..=409.0).contains(s)) {
        return Err(Refusal("the font size isn't valid"));
    }
    let plain = |s: &str| s.chars().all(|c| writable(c) && !c.is_control());
    let short = |f: &String| !f.trim().is_empty() && f.encode_utf16().count() <= 31;
    if !format.font.iter().all(|f| short(f) && plain(f)) {
        return Err(Refusal("the font's name isn't valid"));
    }
    let coded = |n: &String| {
        // Marks and brackets must close, or Excel would repair the file.
        let quotes = n.matches('"').count().is_multiple_of(2);
        let brackets = n.matches('[').count() == n.matches(']').count();
        let ends = !n.ends_with(['\\', '_', '*']) && n.matches(';').count() <= 3;
        !n.is_empty() && n.encode_utf16().count() <= 255 && plain(n) && quotes && brackets && ends
    };
    if !format.number.iter().all(coded) {
        return Err(Refusal("the number format isn't valid"));
    }
    Ok(())
}

/// The part that holds the formats, made if the workbook has none.
fn part(draft: &mut Draft, main: &str) -> Result<String, Refusal> {
    let links = draft.links(main)?;
    if let Some(link) = links.into_iter().find(|l| l.kind == "styles") {
        return link.target.ok_or(UNREADABLE);
    }
    let folder = main.rsplit_once('/').map_or("", |m| m.0);
    let name = draft.free_name(folder, "styles");
    let space = if draft.strict()? {
        "http://purl.oclc.org/ooxml/spreadsheetml/main"
    } else {
        "http://schemas.openxmlformats.org/spreadsheetml/2006/main"
    };
    let made = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
         <styleSheet xmlns=\"{space}\"><fonts count=\"1\"><font><sz val=\"11\"/><name val=\"Calibri\"/>\
         </font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill>\
         <fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border/>\
         </borders><cellStyleXfs count=\"1\"><xf/></cellStyleXfs><cellXfs count=\"1\"><xf xfId=\"0\"/>\
         </cellXfs></styleSheet>"
    );
    draft.put(&name, made);
    draft.declare(&name, "spreadsheetml.styles")?;
    draft.link(main, "styles", &format!("/{name}"))?;
    Ok(name)
}

/// An element's attributes with some set, or taken away, and the prefixes it
/// declares for them.
pub(crate) fn attributed(xml: &Xml, node: usize, sets: &[(&str, Option<String>)]) -> String {
    let mut made = xml.declared(node);
    for attribute in &xml.nodes[node].attributes {
        if !sets.iter().any(|(name, _)| attribute.plain(name)) {
            made += &xml.source[attribute.span.clone()];
        }
    }
    for (name, value) in sets {
        if let Some(value) = value {
            made += &format!(" {name}=\"{}\"", escape(value));
        }
    }
    made
}

/// A font like another but for what the format states.
fn font(xml: &Xml, like: Option<usize>, p: &str, format: &CellFormat) -> String {
    let mut own: Vec<(&str, String)> = Vec::new();
    let marks = [
        ("b", format.bold),
        ("i", format.italic),
        ("strike", format.strike),
        ("u", format.underline),
    ];
    for (name, on) in marks {
        if let Some(on) = on {
            let off = if name == "u" { "none" } else { "0" };
            own.push((
                name,
                if on {
                    format!("<{p}{name}/>")
                } else {
                    format!("<{p}{name} val=\"{off}\"/>")
                },
            ));
        }
    }
    if let Some(size) = format.size {
        own.push(("sz", format!("<{p}sz val=\"{size}\"/>")));
    }
    if let Some(color) = &format.color {
        let color = color.to_ascii_uppercase();
        own.push(("color", format!("<{p}color rgb=\"FF{color}\"/>")));
    }
    if let Some(name) = &format.font {
        own.push(("name", format!("<{p}name val=\"{}\"/>", escape(name))));
        // These two describe the font there was.
        own.push(("family", String::new()));
        own.push(("scheme", String::new()));
    }
    let mut children: Vec<(usize, String)> = Vec::new();
    let order = [
        "b",
        "i",
        "strike",
        "condense",
        "extend",
        "outline",
        "shadow",
        "u",
        "vertAlign",
        "sz",
        "color",
        "name",
        "family",
        "charset",
        "scheme",
    ];
    let place = |name: &str| order.iter().position(|o| *o == name).unwrap_or(order.len());
    for child in like.into_iter().flat_map(|n| xml.children(n)) {
        let name = xml.nodes[child].local();
        if !own.iter().any(|(o, _)| *o == name) {
            let source = &xml.source[xml.nodes[child].span.clone()];
            children.push((place(name), source.to_owned()));
        }
    }
    children.extend(own.into_iter().map(|(name, made)| (place(name), made)));
    children.sort_by_key(|c| c.0);
    let inner: String = children.into_iter().map(|c| c.1).collect();
    let declared = like.map(|n| xml.declared(n)).unwrap_or_default();
    format!("<{p}font{declared}>{inner}</{p}font>")
}

/// A list that grows: what is added goes to its end.
struct Growing {
    list: &'static str,
    count: usize,
    /// What has to stand between the items there are and the first one made.
    before: Vec<String>,
    made: Vec<String>,
}

impl Growing {
    fn new(xml: &Xml, list: &'static str, item: &'static str) -> Self {
        Self {
            list,
            count: listed(xml, list, item).len(),
            before: Vec::new(),
            made: Vec::new(),
        }
    }

    /// Excel shows the first two fills as none and as grey dots, whatever the file says
    /// they are, so a colour must never be one of them.
    fn fills(xml: &Xml) -> Self {
        let p = xml.nodes[0].prefix();
        let kept = ["none", "gray125"].iter().map(|pattern| {
            format!("<{p}fill><{p}patternFill patternType=\"{pattern}\"/></{p}fill>")
        });
        let mut found = Self::new(xml, "fills", "fill");
        found.before = kept.skip(found.count).collect();
        found
    }

    /// The number of an item, which may have been added already.
    fn add(&mut self, made: String) -> usize {
        let known = self.made.iter().position(|m| *m == made);
        let at = known.unwrap_or_else(|| {
            self.made.push(made);
            self.made.len() - 1
        });
        self.count + self.before.len() + at
    }

    fn write(&self, xml: &Xml, out: &mut Splices) -> Result<(), Refusal> {
        if self.made.is_empty() {
            return Ok(());
        }
        let list = xml.child(0, Ns::Sheet, self.list).ok_or(UNREADABLE)?;
        if let Some(count) = xml.find_attribute(list, Ns::None, "count") {
            let now = self.count + self.before.len() + self.made.len();
            out.replace(count.span.clone(), format!(" count=\"{now}\""));
        }
        append(
            xml,
            list,
            &(self.before.concat() + &self.made.concat()),
            out,
        );
        Ok(())
    }
}

/// The number formats, whose own numbers start past the built-in ones.
struct Codes {
    known: BTreeMap<String, u32>,
    used: BTreeSet<u32>,
    made: Vec<(u32, String)>,
}

impl Codes {
    fn new(xml: &Xml) -> Self {
        let own = listed(xml, "numFmts", "numFmt").into_iter();
        let own = own.filter_map(|n| {
            let code = xml.attribute(n, "formatCode")?.to_owned();
            Some((number::<u32>(xml, n, "numFmtId")?, code))
        });
        // The first to say what a number means is right, and a file may give a
        // built-in one a meaning of its own.
        let mut means: BTreeMap<u32, String> = BTreeMap::new();
        for (id, code) in own.chain(BUILT_IN.iter().map(|b| (b.0, b.1.to_owned()))) {
            means.entry(id).or_insert(code);
        }
        // A number that a format names without saying what it means isn't free either.
        let named = (0..xml.nodes.len()).filter_map(|n| number::<u32>(xml, n, "numFmtId"));
        let used = means.keys().copied().chain(named).collect();
        let known = means.into_iter().map(|(id, code)| (code, id)).collect();
        Self {
            known,
            used,
            made: Vec::new(),
        }
    }

    fn number(&mut self, code: &str) -> u32 {
        if let Some(known) = self.known.get(code) {
            return *known;
        }
        let mut free = (164..u32::MAX).filter(|id| !self.used.contains(id));
        let id = free.next().unwrap_or(u32::MAX);
        self.used.insert(id);
        self.known.insert(code.to_owned(), id);
        self.made.push((id, code.to_owned()));
        id
    }

    fn write(&self, xml: &Xml, p: &str, out: &mut Splices) {
        if self.made.is_empty() {
            return;
        }
        let items = self.made.iter().map(|(id, code)| {
            format!(
                "<{p}numFmt numFmtId=\"{id}\" formatCode=\"{}\"/>",
                escape(code)
            )
        });
        let items: String = items.collect();
        match xml.child(0, Ns::Sheet, "numFmts") {
            Some(list) => {
                if let Some(count) = xml.find_attribute(list, Ns::None, "count") {
                    let now = listed(xml, "numFmts", "numFmt").len() + self.made.len();
                    out.replace(count.span.clone(), format!(" count=\"{now}\""));
                }
                append(xml, list, &items, out);
            }
            None => {
                let count = self.made.len();
                let made = format!("<{p}numFmts count=\"{count}\">{items}</{p}numFmts>");
                prepend(xml, 0, &made, out);
            }
        }
    }
}

/// A format like another but for what `format` states, as an `xf`.
fn cell(
    xml: &Xml,
    like: usize,
    format: &CellFormat,
    (fonts, fills, codes): (&mut Growing, &mut Growing, &mut Codes),
) -> String {
    // A font or a fill goes into another list than the format itself.
    let (p, root) = (xml.nodes[like].prefix(), xml.nodes[0].prefix());
    let mut sets: Vec<(&str, Option<String>)> = Vec::new();
    let worded = CellFormat {
        number: None,
        fill: None,
        align: None,
        wrap: None,
        ..format.clone()
    };
    if worded != CellFormat::default() {
        let all = listed(xml, "fonts", "font");
        let own = number::<usize>(xml, like, "fontId").unwrap_or(0);
        let id = fonts.add(font(xml, all.get(own).copied(), root, format));
        sets.push(("fontId", Some(id.to_string())));
        sets.push(("applyFont", Some("1".to_owned())));
    }
    if let Some(fill) = &format.fill {
        let made = if fill.is_empty() {
            format!("<{root}fill><{root}patternFill patternType=\"none\"/></{root}fill>")
        } else {
            let color = fill.to_ascii_uppercase();
            format!(
                "<{root}fill><{root}patternFill patternType=\"solid\">\
                 <{root}fgColor rgb=\"FF{color}\"/><{root}bgColor indexed=\"64\"/>\
                 </{root}patternFill></{root}fill>"
            )
        };
        sets.push(("fillId", Some(fills.add(made).to_string())));
        sets.push(("applyFill", Some("1".to_owned())));
    }
    if let Some(code) = &format.number {
        sets.push(("numFmtId", Some(codes.number(code).to_string())));
        sets.push(("applyNumberFormat", Some("1".to_owned())));
    }
    let alignment = xml.child(like, Ns::Sheet, "alignment");
    let mut aligned: Vec<(&str, Option<String>)> = Vec::new();
    if let Some(align) = format.align {
        let value = match align {
            Horizontal::General => "general",
            Horizontal::Left => "left",
            Horizontal::Center => "center",
            Horizontal::Right => "right",
        };
        aligned.push(("horizontal", Some(value.to_owned())));
    }
    if let Some(wrap) = format.wrap {
        aligned.push(("wrapText", Some(u8::from(wrap).to_string())));
    }
    let mut inner = String::new();
    if !aligned.is_empty() {
        sets.push(("applyAlignment", Some("1".to_owned())));
        let kept = match alignment {
            Some(node) => attributed(xml, node, &aligned),
            None => {
                let each = aligned.iter();
                let each = each.filter_map(|(n, v)| Some(format!(" {n}=\"{}\"", v.as_ref()?)));
                each.collect()
            }
        };
        inner = format!("<{p}alignment{kept}/>");
    }
    for child in xml.children(like) {
        if aligned.is_empty() || Some(child) != alignment {
            inner += &xml.source[xml.nodes[child].span.clone()];
        }
    }
    format!("<{p}xf{}>{inner}</{p}xf>", attributed(xml, like, &sets))
}

/// Whether a format names an item of a list by a number past its end. `unsaid` is what
/// one that gives no number has.
fn beyond(xml: &Xml, items: &Growing, name: &str, unsaid: Option<usize>) -> bool {
    let mut formats = ["cellXfs", "cellStyleXfs"]
        .into_iter()
        .flat_map(|list| listed(xml, list, "xf"));
    formats.any(|xf| {
        let own = number::<usize>(xml, xf, name).or(unsaid);
        own.is_some_and(|own| own >= items.count)
    })
}

/// Adds the formats that cells of these styles are to have, and gives each
/// style's new number. `highest` is the highest style that anything in the
/// workbook names.
pub(crate) fn restyled(
    draft: &mut Draft,
    main: &str,
    styles: &[u32],
    highest: u32,
    format: &CellFormat,
) -> Result<BTreeMap<u32, u32>, Refusal> {
    sound(format)?;
    let part = part(draft, main)?;
    let mut found = BTreeMap::new();
    draft.change(&part, |xml, out| {
        if xml.uncertain(0) {
            return Err(UNREADABLE);
        }
        let own = listed(xml, "cellXfs", "xf");
        let mut fonts = Growing::new(xml, "fonts", "font");
        let mut fills = Growing::fills(xml);
        let mut cells = Growing::new(xml, "cellXfs", "xf");
        let mut codes = Codes::new(xml);
        let now = formats(xml);
        if own.is_empty() {
            return Err(UNREADABLE);
        }
        for &style in styles {
            let like = *own.get(style as usize).ok_or(NO_FORMAT)?;
            if merged(&now[style as usize], format) == now[style as usize] {
                found.insert(style, style);
                continue;
            }
            let made = cell(xml, like, format, (&mut fonts, &mut fills, &mut codes));
            found.insert(style, cells.add(made) as u32);
        }
        if !cells.made.is_empty() && highest as usize >= cells.count {
            return Err(NO_FORMAT);
        }
        // Without a font's number it is the first one. Without a fill's it is none, which
        // the first one always is.
        for (items, name, unsaid) in [(&fonts, "fontId", Some(0)), (&fills, "fillId", None)] {
            if !items.made.is_empty() && beyond(xml, items, name, unsaid) {
                return Err(NO_LOOK);
            }
        }
        if cells.count + cells.made.len() > MOST {
            return Err(Refusal("the workbook can't hold more formats"));
        }
        codes.write(xml, xml.nodes[0].prefix(), out);
        fonts.write(xml, out)?;
        fills.write(xml, out)?;
        cells.write(xml, out)
    })?;
    Ok(found)
}

/// What a cell of one format looks like once another is set on it.
pub(crate) fn merged(had: &CellFormat, set: &CellFormat) -> CellFormat {
    let upper = |c: &Option<String>| c.as_ref().map(|c| c.to_ascii_uppercase());
    let set = set.clone();
    CellFormat {
        color: upper(&set.color).or(had.color.clone()),
        fill: upper(&set.fill).or(had.fill.clone()),
        number: set.number.or(had.number.clone()),
        bold: set.bold.or(had.bold),
        italic: set.italic.or(had.italic),
        underline: set.underline.or(had.underline),
        strike: set.strike.or(had.strike),
        size: set.size.or(had.size),
        font: set.font.or(had.font.clone()),
        align: set.align.or(had.align),
        wrap: set.wrap.or(had.wrap),
    }
}

/// The styles part's name, if there is one.
pub(crate) fn name(draft: &Draft, main: &str) -> Result<Option<String>, Refusal> {
    let mut links = draft.links(main)?.into_iter();
    let link = links.find(|l| l.kind == "styles");
    Ok(link.and_then(|l| l.target).filter(|t| draft.has(t)))
}
