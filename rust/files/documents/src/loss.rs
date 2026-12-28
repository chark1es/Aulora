//! What an edit takes away for good, as the file holds it: more than a client is shown, such
//! as a speaker's notes or which picture it is. Whoever made the edit for an older version
//! must not take away anything that they haven't seen.

use crate::{
    Edit, Format, Refusal,
    deck::SlideEdit,
    parts::{self, Link, Parts},
    sheet, slides, wordml,
    xml::{Ns, Xml},
};
use std::collections::BTreeSet;

/// Two that are equal lose the same.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Loss(Vec<Piece>);

#[derive(Clone, Debug, PartialEq, Eq)]
enum Piece {
    /// Markup or a value, as it is written.
    Text(String),
    /// A part that goes along, by its size and the checksum that the package keeps of it.
    Part { kind: String, size: u64, crc: u64 },
}

/// What a part names and doesn't take along, because others need it too.
const STAYS: [&str; 6] = [
    "slide",
    "slideLayout",
    "slideMaster",
    "notesMaster",
    "handoutMaster",
    "theme",
];

impl Loss {
    pub(crate) fn text(&mut self, text: impl Into<String>) {
        self.0.push(Piece::Text(text.into()));
    }

    /// A part with everything that it leads to.
    fn part(
        &mut self,
        parts: &Parts,
        kind: &str,
        part: usize,
        seen: &mut BTreeSet<usize>,
    ) -> Result<(), Refusal> {
        if !seen.insert(part) {
            return Ok(());
        }
        let entry = &parts.archive.entries[part];
        self.0.push(Piece::Part {
            kind: kind.to_owned(),
            size: entry.unpacked,
            crc: entry.crc,
        });
        self.around(parts, &parts.name(part), seen)
    }

    /// Everything that a part leads to, but not the part itself.
    pub(crate) fn around(
        &mut self,
        parts: &Parts,
        name: &str,
        seen: &mut BTreeSet<usize>,
    ) -> Result<(), Refusal> {
        if let Some(links) = parts.find(&parts::relationships(name)) {
            // With the addresses that lead out of the file.
            self.text(parts.text(links)?);
        }
        for link in parts.links(name)? {
            let target = link.target.as_deref().and_then(|name| parts.find(name));
            if let Some(target) = target.filter(|_| !STAYS.contains(&link.kind.as_str())) {
                self.part(parts, &link.kind, target, seen)?;
            }
        }
        Ok(())
    }

    /// An element, and what it leads to, such as a picture.
    fn element(
        &mut self,
        parts: &Parts,
        (links, known): (&Xml, &[Link]),
        (xml, node): (&Xml, usize),
    ) -> Result<(), Refusal> {
        self.text(&xml.source[xml.nodes[node].span.clone()]);
        let under = std::iter::once(node).chain(xml.descendants(node));
        for id in under.flat_map(|n| xml.linked(n)) {
            let own = links.children(0).find(|&n| {
                links.is(n, Ns::Rel, "Relationship") && links.attribute(n, "Id") == Some(id)
            });
            if let Some(own) = own {
                self.text(&links.source[links.nodes[own].span.clone()]);
            }
            let link = known.iter().find(|link| link.id == id);
            let target = link.and_then(|link| Some((link, parts.find(link.target.as_deref()?)?)));
            if let Some((link, target)) = target {
                self.part(parts, &link.kind, target, &mut BTreeSet::new())?;
            }
        }
        Ok(())
    }
}

fn word(parts: &Parts, main: usize, edit: &wordml::WordEdit) -> Result<Option<Loss>, Refusal> {
    let source = parts.text(main)?;
    let xml = Xml::parse(&source, parts)?;
    let Some(gone) = wordml::gone(&xml, edit)? else {
        return Ok(None);
    };
    let name = parts.name(main);
    let links = match parts.find(&parts::relationships(&name)) {
        Some(part) => parts.text(part)?,
        None => "<none/>".to_owned(),
    };
    let known = parts.links_in(&links, &name)?;
    let links = Xml::parse(&links, parts)?;
    let mut loss = Loss::default();
    for node in gone {
        loss.element(parts, (&links, &known), (&xml, node))?;
    }
    Ok(Some(loss))
}

/// None for an edit that takes nothing away, and for a place that isn't there.
pub(crate) fn of(
    parts: &Parts,
    main: usize,
    format: Format,
    edit: &Edit,
) -> Result<Option<Loss>, Refusal> {
    match (format, edit) {
        (Format::Docx, Edit::WordStructure(edit)) => word(parts, main, edit),
        (Format::Pptx, Edit::SlideStructure(SlideEdit::RemoveSlide { slide, .. })) => {
            let (slides, _) = slides::order(parts, main)?;
            let Some(&part) = slides.get(*slide) else {
                return Ok(None);
            };
            let mut loss = Loss::default();
            loss.part(parts, "slide", part, &mut BTreeSet::new())?;
            Ok(Some(loss))
        }
        (Format::Xlsx, Edit::SheetStructure(edit)) => sheet::loses(parts, main, edit),
        _ => Ok(None),
    }
}
