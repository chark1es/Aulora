//! Formulas that stand in no cell, and can read any sheet: rules of a sheet, also the newer
//! ones that Excel keeps apart, columns of tables, shapes that show a cell, and controls.
//! Excel writes every list to choose from that stands on another sheet in the newer way.

use crate::{
    Refusal,
    draft::Draft,
    xml::{Ns, Xml},
};
use std::collections::BTreeSet;

pub(crate) const CONTROL: Refusal =
    Refusal("a button or a list on a sheet uses cells of that sheet, which can't be changed yet");

/// The parts that a sheet leads to and that hold formulas, by the kind of their link.
const KINDS: [&str; 4] = ["table", "drawing", "ctrlProp", "vmlDrawing"];

/// Where a formula stands: the text of an element, or an attribute.
pub(crate) struct Held {
    pub node: usize,
    pub attribute: Option<&'static str>,
    pub text: String,
}

/// Whether a formula there is only read. The same control is written down up to three times, and
/// programs differ in which of them they follow.
pub(crate) fn fixed(kind: &str, held: &Held) -> bool {
    matches!(kind, "ctrlProp" | "vmlDrawing")
        || matches!(held.attribute, Some("linkedCell" | "listFillRange"))
}

/// The formulas in a part of this kind, where `sheet` is a sheet itself without its cells.
pub(crate) fn held(xml: &Xml, kind: &str) -> Vec<Held> {
    let mut all = Vec::new();
    let mut add = |node: usize, attribute: Option<&'static str>| {
        let text = match attribute {
            Some(name) => xml.attribute(node, name).unwrap_or_default(),
            None => xml.nodes[node].text.as_str(),
        };
        if !text.trim().is_empty() {
            let text = text.to_owned();
            all.push(Held {
                node,
                attribute,
                text,
            });
        }
    };
    for (node, element) in xml.nodes.iter().enumerate() {
        let known = element.ns == Ns::Sheet;
        match (kind, element.local()) {
            ("sheet", "formula" | "formula1" | "formula2") if known => add(node, None),
            // `xm:f`, inside of whatever is newer.
            ("sheet", "f") if element.ns == Ns::Other => add(node, None),
            ("sheet", "controlPr") => {
                add(node, Some("linkedCell"));
                add(node, Some("listFillRange"));
            }
            ("table", "calculatedColumnFormula" | "totalsRowFormula") if known => add(node, None),
            // A picture that shows cells, and a shape that shows one.
            ("drawing", "cameraTool") => add(node, Some("cellRange")),
            ("drawing", _) => add(node, Some("textlink")),
            ("ctrlProp", _) => {
                for name in ["fmlaGroup", "fmlaLink", "fmlaRange", "fmlaTxbx"] {
                    add(node, Some(name));
                }
            }
            ("vmlDrawing", "FmlaGroup" | "FmlaLink" | "FmlaPict" | "FmlaRange" | "FmlaTxbx") => {
                add(node, None);
            }
            _ => {}
        }
    }
    all
}

/// The parts that `sheet` leads to and that can hold formulas, with their kinds.
pub(crate) fn parts(
    draft: &Draft,
    sheet: &str,
) -> Result<BTreeSet<(&'static str, String)>, Refusal> {
    let links = draft.links(sheet)?.into_iter();
    let known = links.filter_map(|link| {
        let kind = KINDS.into_iter().find(|kind| *kind == link.kind)?;
        Some((kind, link.target?))
    });
    Ok(known.filter(|(_, part)| draft.has(part)).collect())
}

/// What the formulas of such a part say.
pub(crate) fn texts(draft: &Draft, kind: &str, part: &str) -> Result<Vec<String>, Refusal> {
    let read = || {
        let source = draft.text(part)?;
        let xml = Xml::parse(&source, draft.parts)?;
        let found = held(&xml, kind).into_iter();
        Ok::<Vec<String>, Refusal>(found.map(|held| held.text).collect())
    };
    let found = read();
    if kind == "vmlDrawing" && found.is_err() {
        // Office doesn't always write valid XML there. Most hold only notes and no formula.
        let source = draft.text(part).map_err(|_| CONTROL)?;
        return match source.contains("Fmla") {
            true => Err(CONTROL),
            false => Ok(Vec::new()),
        };
    }
    found
}
