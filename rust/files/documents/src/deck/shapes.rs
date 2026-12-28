//! Where a shape is and how it is painted.

use super::model::{Geometry, Line, Paint, ShapeKind, anatomy, listed, number, placed};
use super::props;
use crate::{
    Refusal,
    draft::prepend,
    xml::{Ns, Splices, Xml, escape},
};

const LOCKED: Refusal = Refusal("the shape is locked");
/// Far off any slide: four thousand inches.
const FAR: i64 = 4_000 * 914_400;

/// The one shape with this ID, and whether it is in a group.
fn find(xml: &Xml, id: u32) -> Result<(usize, bool), Refusal> {
    let own = |&(node, _): &(usize, bool)| {
        let anatomy = anatomy(xml, node);
        let naming = anatomy.and_then(|a| xml.child(node, Ns::Slide, a.naming));
        let naming = naming.and_then(|n| xml.child(n, Ns::Slide, "cNvPr"));
        naming.and_then(|n| number::<u32>(xml, n, "id")) == Some(id)
    };
    let mut found = listed(xml).into_iter().filter(own);
    let first = found.next().ok_or(Refusal("no such shape"))?;
    if found.next().is_some() {
        return Err(Refusal("two shapes share that ID"));
    }
    Ok(first)
}

/// Whether the shape says it mustn't be changed so.
fn locked(xml: &Xml, node: usize, naming: &str, locks: &[&str]) -> bool {
    let naming = xml.child(node, Ns::Slide, naming);
    let under = naming.into_iter().flat_map(|n| xml.descendants(n));
    let mut held = under.filter(|&n| xml.nodes[n].local().ends_with("Locks"));
    held.any(|n| {
        let mut locks = locks.iter();
        locks.any(|l| matches!(xml.attribute(n, l), Some("1" | "true")))
    })
}

fn sound(geometry: &Geometry) -> bool {
    let near = |n: i64| (-FAR..=FAR).contains(&n);
    let long = |n: i64| (0..=FAR).contains(&n);
    near(geometry.x)
        && near(geometry.y)
        && long(geometry.width)
        && long(geometry.height)
        && (-21_600_000..=21_600_000).contains(&geometry.rotation)
}

pub(crate) fn place(
    xml: &Xml,
    id: u32,
    seen: Option<Geometry>,
    to: &Geometry,
    out: &mut Splices,
) -> Result<(), Refusal> {
    let (node, grouped) = find(xml, id)?;
    let anatomy = anatomy(xml, node).ok_or(Refusal("no such shape"))?;
    if grouped {
        return Err(Refusal("the shape is part of a group"));
    }
    if !sound(to) {
        return Err(Refusal("the shape would be too large or too far away"));
    }
    let sized = seen.map(|s| (s.width, s.height)) != Some((to.width, to.height));
    let turned = seen.map(|s| s.rotation) != Some(to.rotation);
    let locks = [(true, "noMove"), (sized, "noResize"), (turned, "noRot")];
    let locks: Vec<&str> = locks.iter().filter(|l| l.0).map(|l| l.1).collect();
    if locked(xml, node, anatomy.naming, &locks) {
        return Err(LOCKED);
    }
    let framed = matches!(anatomy.kind, ShapeKind::Table | ShapeKind::Frame);
    let flipped = to.flip_horizontal || to.flip_vertical;
    if framed && (to.rotation != 0 || flipped) {
        return Err(Refusal("a table, chart or diagram can't be turned"));
    }
    if anatomy.kind == ShapeKind::Table && sized {
        return Err(Refusal("a table is as large as its rows and columns"));
    }
    let look = xml.child(node, Ns::Slide, anatomy.look);
    let (a, uri) = props::prefix(xml, look.unwrap_or(node))?;
    let declared = uri.map(|uri| format!(" xmlns:a=\"{}\"", escape(&uri)));
    let declared = declared.unwrap_or_default();
    let had = placed(xml, node, &anatomy);
    // A group's own space, which what it holds is measured in, stays.
    let space = had.into_iter().flat_map(|n| xml.children(n));
    let space = space.filter(|&n| matches!(xml.nodes[n].local(), "chOff" | "chExt"));
    let space: String = space
        .map(|n| &xml.source[xml.nodes[n].span.clone()])
        .collect();
    let name = if framed {
        format!("{}xfrm", xml.nodes[node].prefix())
    } else {
        format!("{a}xfrm")
    };
    let mut marks = String::new();
    if to.rotation != 0 {
        marks += &format!(" rot=\"{}\"", to.rotation);
    }
    for (on, name) in [(to.flip_horizontal, "flipH"), (to.flip_vertical, "flipV")] {
        if on {
            marks += &format!(" {name}=\"1\"");
        }
    }
    let made = format!(
        "<{name}{declared}{marks}><{a}off x=\"{}\" y=\"{}\"/><{a}ext cx=\"{}\" cy=\"{}\"/>{space}</{name}>",
        to.x, to.y, to.width, to.height
    );
    match had {
        Some(had) => out.replace(xml.nodes[had].span.clone(), made),
        None if framed => return Err(Refusal("the slide is unreadable")),
        None => {
            let look = look.ok_or(Refusal("the slide is unreadable"))?;
            prepend(xml, look, &made, out);
        }
    }
    Ok(())
}

pub(crate) fn style(
    xml: &Xml,
    id: u32,
    fill: Option<&Paint>,
    line: Option<&Line>,
    out: &mut Splices,
) -> Result<(), Refusal> {
    let (node, _) = find(xml, id)?;
    let anatomy = anatomy(xml, node).ok_or(Refusal("no such shape"))?;
    let fits = match anatomy.kind {
        ShapeKind::Shape => true,
        ShapeKind::Picture | ShapeKind::Connector => fill.is_none(),
        _ => false,
    };
    if !fits {
        return Err(Refusal("that kind of shape can't be painted so"));
    }
    let look = xml.child(node, Ns::Slide, anatomy.look);
    let look = look.ok_or(Refusal("the slide is unreadable"))?;
    let (a, uri) = props::prefix(xml, look)?;
    let mut sets = props::shape_sets(xml, look, &a, fill, line)?;
    if sets.children.is_empty() {
        return Ok(());
    }
    if uri.is_some() {
        sets.attributes.push(("xmlns:a", uri));
    }
    let made = props::rebuilt(xml, Some(look), "", props::SHAPE, &sets)?;
    out.replace(xml.nodes[look].span.clone(), made);
    Ok(())
}
