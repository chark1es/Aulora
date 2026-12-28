//! Property elements, whose children stand in the order the schema gives. A
//! property that isn't touched is copied as it was, known or not.

use super::model::{Align, TextFormat};
use crate::{
    Refusal,
    xml::{Ns, Xml, escape, writable},
};

const RUN: &str = "rStyle rFonts b bCs i iCs caps smallCaps strike dstrike outline shadow emboss \
    imprint noProof snapToGrid vanish webHidden color spacing w kern position sz szCs highlight u \
    effect bdr shd fitText vertAlign rtl cs em lang eastAsianLayout specVanish oMath";
const PARAGRAPH: &str = "pStyle keepNext keepLines pageBreakBefore framePr widowControl numPr \
    suppressLineNumbers pBdr shd tabs suppressAutoHyphens kinsoku wordWrap overflowPunct \
    topLinePunct autoSpaceDE autoSpaceDN bidi adjustRightInd snapToGrid spacing ind \
    contextualSpacing mirrorIndents suppressOverlap jc textDirection textAlignment \
    textboxTightWrap outlineLvl divId cnfStyle rPr sectPr pPrChange";

/// Which properties an element holds.
#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Run,
    Paragraph,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Run => "rPr",
            Self::Paragraph => "pPr",
        }
    }

    /// Where a property stands among the others. One the schema doesn't know
    /// goes last.
    fn place(self, name: &str) -> usize {
        let order = match self {
            Self::Run => RUN,
            Self::Paragraph => PARAGRAPH,
        };
        let mut names = order.split_whitespace();
        names.position(|n| n == name).unwrap_or(usize::MAX)
    }
}

/// A property and the element to state it with; None takes it away.
pub(crate) type Set = (&'static str, Option<String>);

/// The element `node`, or a new one, with the properties set. Nothing at all if
/// it would be empty and there was none.
pub(crate) fn rebuilt(
    xml: &Xml,
    node: Option<usize>,
    p: &str,
    kind: Kind,
    sets: &[Set],
) -> Result<String, Refusal> {
    let mut children: Vec<(usize, String)> = Vec::new();
    if let Some(node) = node {
        if xml.uncertain(node) || xml.nodes[node].marked {
            let why = "the formatting there holds markup that an edit would lose";
            return Err(Refusal(why));
        }
        for child in xml.children(node) {
            let element = &xml.nodes[child];
            let word = element.ns == Ns::Word;
            if word && sets.iter().any(|(name, _)| *name == element.local()) {
                continue;
            }
            let place = if word {
                kind.place(element.local())
            } else {
                usize::MAX
            };
            children.push((place, xml.source[element.span.clone()].to_owned()));
        }
    }
    for (name, made) in sets {
        if let Some(made) = made {
            let place = kind.place(name);
            // After all that may stand before it, whatever order those are in.
            let at = children.iter().rposition(|(other, _)| *other <= place);
            children.insert(at.map_or(0, |at| at + 1), (place, made.clone()));
        }
    }
    if node.is_none() && children.is_empty() {
        return Ok(String::new());
    }
    let inner: String = children.into_iter().map(|(_, made)| made).collect();
    let name = kind.name();
    Ok(match node.map(|n| &xml.nodes[n]) {
        // With whatever attributes it has.
        Some(element) if !element.empty => {
            let open = &xml.source[element.span.start..element.content.start];
            format!("{open}{inner}</{}>", element.qname)
        }
        _ => format!("<{p}{name}>{inner}</{p}{name}>"),
    })
}

fn toggled(p: &str, name: &str, on: bool) -> String {
    if on {
        format!("<{p}{name}/>")
    } else {
        format!("<{p}{name} {p}val=\"0\"/>")
    }
}

/// Whether the text a format names can be written.
fn sound(format: &TextFormat) -> Result<(), Refusal> {
    let hex = |c: &String| c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit());
    if !format.color.iter().all(hex) {
        return Err(Refusal("the colour isn't six hexadecimal digits"));
    }
    if !format.size.iter().all(|s| (2..=3276).contains(s)) {
        return Err(Refusal("the font size isn't valid"));
    }
    let named = |f: &String| {
        let short = !f.trim().is_empty() && f.chars().count() <= 31;
        short && f.chars().all(|c| writable(c) && !c.is_control())
    };
    if !format.font.iter().all(named) {
        return Err(Refusal("the font's name isn't valid"));
    }
    Ok(())
}

/// The run properties that say what `format` states. `p` is the prefix, which
/// WordprocessingML's attributes need: without one they can't be told apart.
pub(crate) fn run_sets(
    xml: &Xml,
    props: Option<usize>,
    p: &str,
    format: &TextFormat,
    clear: bool,
) -> Result<Vec<Set>, Refusal> {
    sound(format)?;
    if p.is_empty() {
        return Err(NO_PREFIX);
    }
    let mut sets: Vec<Set> = Vec::new();
    let mut set = |name, made: Option<String>| {
        if made.is_some() || clear {
            sets.push((name, made));
        }
    };
    let fonts = props.and_then(|n| xml.child(n, Ns::Word, "rFonts"));
    let eastern = fonts.and_then(|f| xml.own(f, "eastAsia"));
    let eastern = eastern.map(|f| format!(" {p}eastAsia=\"{}\"", escape(f)));
    let font = format.font.as_ref().map(|font| {
        let (font, eastern) = (escape(font), eastern.unwrap_or_default());
        format!("<{p}rFonts {p}ascii=\"{font}\" {p}hAnsi=\"{font}\"{eastern} {p}cs=\"{font}\"/>")
    });
    set("rFonts", font);
    // Word reads the second of each for Arabic, Hebrew and the like.
    for name in ["b", "bCs"] {
        set(name, format.bold.map(|on| toggled(p, name, on)));
    }
    for name in ["i", "iCs"] {
        set(name, format.italic.map(|on| toggled(p, name, on)));
    }
    set("strike", format.strike.map(|on| toggled(p, "strike", on)));
    let color = format.color.as_ref();
    let color = color.map(|c| format!("<{p}color {p}val=\"{}\"/>", c.to_ascii_uppercase()));
    set("color", color);
    for name in ["sz", "szCs"] {
        let size = format.size;
        set(name, size.map(|s| format!("<{p}{name} {p}val=\"{s}\"/>")));
    }
    let line = |on| if on { "single" } else { "none" };
    let line = format.underline.map(line);
    set("u", line.map(|l| format!("<{p}u {p}val=\"{l}\"/>")));
    Ok(sets)
}

pub(crate) const NO_PREFIX: Refusal =
    Refusal("the document's markup is written in a way this editor can't add to");

pub(crate) fn align(p: &str, align: Align) -> String {
    let value = match align {
        Align::Left => "left",
        Align::Center => "center",
        Align::Right => "right",
        Align::Justify => "both",
    };
    format!("<{p}jc {p}val=\"{value}\"/>")
}
