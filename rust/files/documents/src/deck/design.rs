//! What a slide takes from its design: the colours of the theme, and what is behind everything.
//! It is only told to be shown. Nothing here can make a file unreadable: what isn't as it should
//! be is left out.

use crate::{
    Refusal,
    parts::{Link, Parts},
    xml::{Ns, Xml},
};
use serde::Serialize;
use std::collections::HashMap;

/// The largest picture that is given out, in bytes.
const MOST: u64 = 20 << 20;

/// A picture in the file, and what of it is shown.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Image {
    /// The name of its part, for [`Document::image`](crate::Document::image).
    pub part: String,
    /// A checksum of its bytes. The same part with the same sum is the same picture, also in
    /// another version of the file.
    pub sum: u32,
    /// How much is cut off at the left, the top, the right and the bottom, in 100,000ths of its
    /// size. Less than nothing leaves room there.
    pub crop: Option<[i32; 4]>,
}

/// What is behind the shapes of a slide.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Background {
    /// Of a gradient the first one.
    pub color: Option<String>,
    pub image: Option<Image>,
}

type Rgb = [f64; 3];

fn hex(text: &str) -> Option<Rgb> {
    let number = u32::from_str_radix(text, 16)
        .ok()
        .filter(|_| text.len() == 6)?;
    Some([16, 8, 0].map(|shift| f64::from((number >> shift) & 0xff) / 255.0))
}

fn written(color: Rgb) -> String {
    let part = |own: f64| (own.clamp(0.0, 1.0) * 255.0).round() as u8;
    let [r, g, b] = color.map(part);
    format!("{r:02X}{g:02X}{b:02X}")
}

/// Lighter or darker: how light it is goes to `by` parts of what it was, and `more` on top. Its
/// hue and how strong it is stay, as Office does it.
fn lit(color: Rgb, by: f64, more: f64) -> Rgb {
    let [r, g, b] = color;
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let (light, wide) = ((most + least) / 2.0, most - least);
    let new = (light * by + more).clamp(0.0, 1.0);
    let room = |light: f64| 1.0 - (2.0 * light - 1.0).abs();
    // How strong it is, in parts of the most that is possible when it is this light.
    let strong = if room(light) > 0.0 {
        wide / room(light)
    } else {
        0.0
    };
    let (wide_now, middle) = (strong * room(new), light);
    color.map(|own| match wide > 0.0 {
        true => new + (own - middle) / wide * wide_now,
        false => new,
    })
}

/// The colours of a theme, and which of them the names on a slide mean.
#[derive(Clone, Debug, Default)]
pub(crate) struct Design {
    theme: HashMap<String, Rgb>,
    names: HashMap<String, String>,
    behind: Option<Background>,
}

fn names(xml: &Xml, node: Option<usize>) -> HashMap<String, String> {
    let all = node.map(|node| xml.nodes[node].attributes.iter());
    let plain = ["bg1", "tx1", "bg2", "tx2", "hlink", "folHlink"].map(str::to_owned);
    let accents = (1..=6).map(|at| format!("accent{at}"));
    let known: Vec<String> = plain.into_iter().chain(accents).collect();
    let each = all.into_iter().flatten().filter_map(|own| {
        let name = known.iter().find(|name| own.plain(name))?;
        Some((name.clone(), own.value.clone().into_owned()))
    });
    each.collect()
}

impl Design {
    /// The first colour that `holder` holds, with what is done to it.
    fn color(&self, xml: &Xml, holder: usize) -> Option<Rgb> {
        let mut children = xml.children(holder);
        children.find_map(|node| {
            let own = &xml.nodes[node];
            let value = |name: &str| xml.attribute(node, name);
            if own.ns != Ns::Drawing {
                return None;
            }
            let base = match own.local() {
                "srgbClr" => hex(value("val")?)?,
                "sysClr" => hex(value("lastClr")?)?,
                "schemeClr" => {
                    let name = value("val")?;
                    let name = self.names.get(name).map_or(name, String::as_str);
                    *self.theme.get(name)?
                }
                "prstClr" => match value("val")? {
                    "white" => [1.0; 3],
                    "black" => [0.0; 3],
                    _ => return None,
                },
                _ => return None,
            };
            let change = |color: Rgb, node: usize| {
                let own = xml
                    .attribute(node, "val")
                    .and_then(|own| own.parse::<f64>().ok());
                let Some(own) = own.map(|own| own / 100_000.0) else {
                    return color;
                };
                match xml.nodes[node].local() {
                    "lumMod" => lit(color, own, 0.0),
                    "lumOff" => lit(color, 1.0, own),
                    "shade" => color.map(|part| part * own),
                    "tint" => color.map(|part| 1.0 - (1.0 - part) * own),
                    _ => color,
                }
            };
            Some(xml.children(node).fold(base, change))
        })
    }

    /// What an element is filled with, as one colour.
    fn fill(&self, xml: &Xml, holder: usize) -> Option<Rgb> {
        if let Some(solid) = xml.child(holder, Ns::Drawing, "solidFill") {
            return self.color(xml, solid);
        }
        let stops = xml.path(holder, Ns::Drawing, &["gradFill", "gsLst"])?;
        let first = xml.child(stops, Ns::Drawing, "gs")?;
        self.color(xml, first)
    }

    /// The colour of a shape whose own words for it aren't enough: it names one of the theme, has
    /// a gradient, or leaves it to its style.
    pub fn shade(&self, xml: &Xml, node: usize, look: usize) -> Option<String> {
        let all = ["solidFill", "gradFill", "blipFill", "pattFill", "grpFill"];
        let said = all
            .iter()
            .any(|own| xml.child(look, Ns::Drawing, own).is_some());
        if said {
            return self.fill(xml, look).map(written);
        }
        let style = xml.child(node, Ns::Slide, "style")?;
        let named = xml.child(style, Ns::Drawing, "fillRef")?;
        // Nought is no fill.
        let is_some = xml.attribute(named, "idx").is_some_and(|own| own != "0");
        self.color(xml, named).filter(|_| is_some).map(written)
    }

    /// What `part` says is behind it.
    fn behind(&self, parts: &Parts, part: usize, xml: &Xml) -> Option<Background> {
        let own = xml.path(0, Ns::Slide, &["cSld", "bg"])?;
        if let Some(named) = xml.child(own, Ns::Slide, "bgRef") {
            return Some(Background {
                color: self.color(xml, named).map(written),
                image: None,
            });
        }
        let look = xml.child(own, Ns::Slide, "bgPr")?;
        Some(Background {
            color: self.fill(xml, look).map(written),
            image: xml.child(look, Ns::Drawing, "blipFill").and_then(|fill| {
                let links = parts.links(&parts.name(part)).ok()?;
                image(parts, &links, xml, fill)
            }),
        })
    }

    /// The design with the names that this slide or layout gives its colours.
    fn renamed(&self, xml: &Xml) -> Self {
        let own = xml
            .child(0, Ns::Slide, "clrMapOvr")
            .and_then(|over| xml.child(over, Ns::Drawing, "overrideClrMapping"));
        let mut design = self.clone();
        design.names.extend(names(xml, own));
        design
    }

    /// Of a slide: its own background, or that of its layout or its master.
    pub fn of_slide(&self, parts: &Parts, part: usize, xml: &Xml) -> Self {
        let mut design = self.renamed(xml);
        if let Some(own) = design.behind(parts, part, xml) {
            design.behind = Some(own);
        }
        design
    }

    pub fn background(&self) -> Option<Background> {
        self.behind.clone()
    }
}

/// The picture that a `blipFill` shows, if it is in the file. `links` are those of its part.
pub(crate) fn image(parts: &Parts, links: &[Link], xml: &Xml, fill: usize) -> Option<Image> {
    let blip = xml.child(fill, Ns::Drawing, "blip")?;
    let id = xml.find_attribute(blip, Ns::Link, "embed")?;
    let mut links = links.iter().filter(|link| link.kind == "image");
    let found = links.find(|link| link.id == id.value)?.target.as_deref()?;
    let cut = xml.child(fill, Ns::Drawing, "srcRect").map(|cut| {
        let side = |name: &str| xml.attribute(cut, name).and_then(|own| own.parse().ok());
        ["l", "t", "r", "b"].map(|name| side(name).unwrap_or(0))
    });
    let found = parts.find(found)?;
    Some(Image {
        part: parts.name(found),
        sum: parts.archive.entries[found].crc as u32,
        crop: cut.filter(|cut| *cut != [0; 4]),
    })
}

fn theme(parts: &Parts, master: usize) -> Option<HashMap<String, Rgb>> {
    let part = parts.linked(&parts.name(master), "theme").ok()??;
    let source = parts.text(part).ok()?;
    let xml = Xml::parse(&source, parts).ok()?;
    let list = xml.path(0, Ns::Drawing, &["themeElements", "clrScheme"])?;
    let plain = Design::default();
    let each = xml.children(list).filter_map(|node| {
        let name = xml.nodes[node].local().to_owned();
        Some((name, plain.color(&xml, node)?))
    });
    Some(each.collect())
}

/// The design of a layout, from its master and its theme.
pub(crate) fn of_layout(parts: &Parts, layout: usize) -> Design {
    let read = |part: usize| parts.text(part).ok();
    let master = parts.linked(&parts.name(layout), "slideMaster");
    let mut design = Design::default();
    if let Ok(Some(master)) = master
        && let Some(source) = read(master)
        && let Ok(xml) = Xml::parse(&source, parts)
    {
        design.theme = theme(parts, master).unwrap_or_default();
        design.names = names(&xml, xml.child(0, Ns::Slide, "clrMap"));
        design.behind = design.behind(parts, master, &xml);
    }
    if let Some(source) = read(layout)
        && let Ok(xml) = Xml::parse(&source, parts)
    {
        design = design.of_slide(parts, layout, &xml);
    }
    design
}

/// The bytes of a picture in the file. The name has to be one that the file has.
pub(crate) fn bytes(parts: &Parts, name: &str) -> Result<Vec<u8>, Refusal> {
    let missing = Refusal("there is no such picture in the file");
    let part = parts.find(name).ok_or(missing)?;
    let large = Refusal("the picture is too large to be shown");
    if parts.archive.entries[part].unpacked > MOST {
        return Err(large);
    }
    let found = parts.read(part)?;
    let known: [&[u8]; 2] = [b"\x89PNG\r\n\x1a\n", b"\xff\xd8\xff"];
    let webp = found.starts_with(b"RIFF") && found.get(8..12) == Some(b"WEBP");
    if !webp && !known.iter().any(|own| found.starts_with(own)) {
        return Err(missing);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_get_lighter_and_darker_as_in_office() {
        let blue = hex("4472C4").unwrap();
        // Accent 1 of Office's theme, 40% and 80% lighter and 25% darker.
        for (by, more, wanted) in [
            (0.6, 0.4, "8FAADC"),
            (0.2, 0.8, "DAE3F3"),
            (0.75, 0.0, "2F5597"),
        ] {
            let found = hex(&written(lit(blue, by, more))).unwrap();
            let wanted = hex(wanted).unwrap();
            for (one, other) in found.into_iter().zip(wanted) {
                assert!((one - other).abs() <= 2.0 / 255.0, "{found:?} {wanted:?}");
            }
        }
        assert_eq!(written(lit([1.0; 3], 0.5, 0.0)), "808080");
        assert_eq!(written(lit([0.0; 3], 1.0, 0.25)), "404040");
        assert_eq!((hex("12345"), hex("nocolo")), (None, None));
    }
}
