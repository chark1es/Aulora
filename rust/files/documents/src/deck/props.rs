//! DrawingML elements made again with some attributes and children set. What
//! isn't touched is copied as it was, known or not.

use super::model::{Line, Paint};
use crate::{
    Refusal, TextFormat,
    xml::{Ns, Xml, escape, writable},
};

const FILLS: [&str; 6] = [
    "noFill",
    "solidFill",
    "gradFill",
    "blipFill",
    "pattFill",
    "grpFill",
];

/// Children in the order the schema gives.
pub(crate) const RUN: &str = "ln noFill solidFill gradFill blipFill pattFill grpFill effectLst \
    effectDag highlight uLnTx uLn uFillTx uFill latin ea cs sym hlinkClick hlinkMouseOver rtl \
    extLst";
pub(crate) const PARAGRAPH: &str = "lnSpc spcBef spcAft buClrTx buClr buSzTx buSzPct buSzPts \
    buFontTx buFont buNone buAutoNum buChar buBlip tabLst defRPr extLst";
pub(crate) const SHAPE: &str = "xfrm custGeom prstGeom noFill solidFill gradFill blipFill \
    pattFill grpFill ln effectLst effectDag scene3d sp3d extLst";
const LINE: &str = "noFill solidFill gradFill pattFill prstDash custDash round bevel miter \
    headEnd tailEnd extLst";

/// What to set on an element.
#[derive(Default)]
pub(crate) struct Sets {
    /// Attributes; None takes one away.
    pub attributes: Vec<(&'static str, Option<String>)>,
    /// Children that go, whether or not one takes their place.
    pub dropped: Vec<&'static str>,
    pub children: Vec<(&'static str, String)>,
}

/// The element `node`, or a new one of that name, with the sets made.
pub(crate) fn rebuilt(
    xml: &Xml,
    node: Option<usize>,
    name: &str,
    order: &str,
    sets: &Sets,
) -> Result<String, Refusal> {
    let place = |name: &str| {
        let mut names = order.split_whitespace();
        names.position(|n| n == name).unwrap_or(usize::MAX)
    };
    let mut children: Vec<(usize, String)> = Vec::new();
    let mut attributes = String::new();
    if let Some(node) = node {
        if xml.uncertain(node) || xml.nodes[node].marked {
            let why = "the formatting there holds markup that an edit would lose";
            return Err(Refusal(why));
        }
        attributes = kept(xml, node, sets);
        for child in xml.children(node) {
            let element = &xml.nodes[child];
            let known = element.ns == Ns::Drawing;
            let local = element.local();
            let replaced = sets.children.iter().any(|(name, _)| *name == local);
            if known && (replaced || sets.dropped.contains(&local)) {
                continue;
            }
            let at = if known { place(local) } else { usize::MAX };
            children.push((at, xml.source[element.span.clone()].to_owned()));
        }
    }
    for (name, value) in &sets.attributes {
        if let Some(value) = value {
            attributes += &format!(" {name}=\"{}\"", escape(value));
        }
    }
    for (name, made) in &sets.children {
        let own = place(name);
        let at = children.iter().rposition(|(other, _)| *other <= own);
        children.insert(at.map_or(0, |at| at + 1), (own, made.clone()));
    }
    let inner: String = children.into_iter().map(|(_, made)| made).collect();
    let name = node.map_or(name, |n| xml.nodes[n].qname);
    Ok(format!("<{name}{attributes}>{inner}</{name}>"))
}

/// An element's attributes as written, namespaces included, but those set anew.
fn kept(xml: &Xml, node: usize, sets: &Sets) -> String {
    let element = &xml.nodes[node];
    let from = element.span.start + 1 + element.qname.len();
    let end = if element.empty {
        element.span.end - 2
    } else {
        element.content.start - 1
    };
    let (mut made, mut at) = (String::new(), from);
    for attribute in &element.attributes {
        if sets
            .attributes
            .iter()
            .any(|(name, _)| attribute.plain(name))
        {
            made.push_str(&xml.source[at..attribute.span.start]);
            at = attribute.span.end;
        }
    }
    made.push_str(xml.source[at..end].trim_end());
    made
}

pub(crate) fn colour(color: &str) -> Result<String, Refusal> {
    if color.len() == 6 && color.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(color.to_ascii_uppercase())
    } else {
        Err(Refusal("the colour isn't six hexadecimal digits"))
    }
}

/// Puts one paint in the place of whichever there is.
fn painted(a: &str, paint: &Paint, sets: &mut Sets) -> Result<(), Refusal> {
    sets.dropped.extend(FILLS);
    sets.children.push(match paint {
        Paint::None => ("noFill", format!("<{a}noFill/>")),
        Paint::Solid { color } => {
            let color = colour(color)?;
            let made = format!("<{a}solidFill><{a}srgbClr val=\"{color}\"/></{a}solidFill>");
            ("solidFill", made)
        }
    });
    Ok(())
}

pub(crate) fn run_sets(a: &str, format: &TextFormat, clear: bool) -> Result<Sets, Refusal> {
    let mut sets = Sets::default();
    if clear {
        sets.attributes = ["b", "i", "u", "strike", "sz"].map(|n| (n, None)).to_vec();
        sets.dropped.extend(FILLS);
        sets.dropped.push("latin");
    }
    let mut set = |name, value: Option<String>| {
        if value.is_some() {
            sets.attributes.retain(|(n, _)| *n != name);
            sets.attributes.push((name, value));
        }
    };
    let on = |value: bool| u8::from(value).to_string();
    let mark = |value: Option<bool>, yes: &str, no: &str| {
        value.map(|v| if v { yes } else { no }.to_owned())
    };
    set("b", format.bold.map(on));
    set("i", format.italic.map(on));
    set("u", mark(format.underline, "sng", "none"));
    set("strike", mark(format.strike, "sngStrike", "noStrike"));
    if !format.size.iter().all(|s| (2..=8000).contains(s)) {
        return Err(Refusal("the font size isn't valid"));
    }
    set("sz", format.size.map(|s| (s * 50).to_string()));
    if let Some(color) = &format.color {
        let color = color.clone();
        painted(a, &Paint::Solid { color }, &mut sets)?;
    }
    if let Some(font) = &format.font {
        let sound = !font.trim().is_empty() && font.chars().count() <= 31;
        if !sound || !font.chars().all(|c| writable(c) && !c.is_control()) {
            return Err(Refusal("the font's name isn't valid"));
        }
        let made = format!("<{a}latin typeface=\"{}\"/>", escape(font));
        sets.children.push(("latin", made));
    }
    Ok(sets)
}

/// The fill and line a shape is given. `look` is its properties' element.
pub(crate) fn shape_sets(
    xml: &Xml,
    look: usize,
    a: &str,
    fill: Option<&Paint>,
    line: Option<&Line>,
) -> Result<Sets, Refusal> {
    let mut sets = Sets::default();
    if let Some(fill) = fill {
        painted(a, fill, &mut sets)?;
    }
    if let Some(line) = line {
        let mut own = Sets::default();
        if let Some(paint) = &line.paint {
            painted(a, paint, &mut own)?;
        }
        if let Some(width) = line.width {
            // The schema's own bound: 1,584 points.
            if width > 20_116_800 {
                return Err(Refusal("the line's width isn't valid"));
            }
            own.attributes.push(("w", Some(width.to_string())));
        }
        let had = xml.child(look, Ns::Drawing, "ln");
        let made = rebuilt(xml, had, &format!("{a}ln"), LINE, &own)?;
        sets.children.push(("ln", made));
    }
    Ok(sets)
}

/// The prefix DrawingML has inside an element. Where it has none, since some
/// programs declare it on each element that uses it, `a` and what it is to stand
/// for.
pub(crate) fn prefix(xml: &Xml, node: usize) -> Result<(String, Option<String>), Refusal> {
    let mut known: Vec<&str> = Vec::new();
    for (prefix, (ns, _)) in xml.scope(node) {
        if ns == Ns::Drawing && !prefix.is_empty() {
            known.push(prefix);
        }
    }
    if let Some(prefix) = known.into_iter().min() {
        return Ok((format!("{prefix}:"), None));
    }
    let drawn = xml.nodes.iter().position(|n| n.ns == Ns::Drawing);
    let scope = drawn.map(|n| xml.scope(n)).unwrap_or_default();
    let uri = scope.into_values().find(|(ns, _)| *ns == Ns::Drawing);
    let (_, uri) = uri.ok_or(Refusal(
        "the slide's markup is written in a way this editor can't add to",
    ))?;
    Ok(("a:".to_owned(), Some(uri.into_owned())))
}
