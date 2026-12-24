//! Writes an edit's files and what was asked for, for the checks in `oracle/`,
//! which share no code with the editor.

use aulora_pdf::{Highlight, Page};
use serde_json::{Value, json};
use std::path::Path;

/// What the oracles are told of one highlight: where it was asked for, in the
/// page's own space.
fn asked(highlight: &Highlight) -> Value {
    let quads: Vec<f64> = highlight
        .quads
        .iter()
        .flat_map(|q| [q.top_left, q.top_right, q.bottom_left, q.bottom_right])
        .flat_map(|p| [p.x, p.y])
        .collect();
    json!({
        "page": highlight.page,
        "quads": quads,
        "color": highlight.color,
        "opacity": highlight.opacity,
        "author": highlight.author,
        "note": highlight.note,
        "name": highlight.name,
    })
}

fn stated(page: &Page) -> Value {
    let boxed = |r: aulora_pdf::Rect| [r.left, r.bottom, r.right, r.top];
    json!({
        "media": boxed(page.media),
        "crop": boxed(page.crop),
        "rotate": page.rotate,
        "unit": page.user_unit,
    })
}

pub fn write(
    root: &Path,
    name: &str,
    before: &[u8],
    after: &[u8],
    pages: &[Page],
    highlights: &[Highlight],
) {
    let folder = root.join(name);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("before.pdf"), before).unwrap();
    std::fs::write(folder.join("after.pdf"), after).unwrap();
    let said = json!({
        "pages": pages.iter().map(stated).collect::<Vec<_>>(),
        "highlights": highlights.iter().map(asked).collect::<Vec<_>>(),
    });
    std::fs::write(folder.join("case.json"), said.to_string()).unwrap();
}
