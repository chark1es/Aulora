//! Writes an edit's files and what was asked for, for the checks in `oracle/`,
//! which share no code with the editor.
#![allow(dead_code)]

use aulora_pdf::{Highlight, Mark, Page, PageText};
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

fn save(root: &Path, name: &str, files: &[(&str, &[u8])], said: &Value) {
    let folder = root.join(name);
    std::fs::create_dir_all(&folder).unwrap();
    for (file, bytes) in files {
        std::fs::write(folder.join(file), bytes).unwrap();
    }
    std::fs::write(folder.join("case.json"), said.to_string()).unwrap();
}

/// Marks of any kind. Those that aren't highlights are told by the rectangle
/// they stand in.
pub fn marked(
    root: &Path,
    name: &str,
    before: &[u8],
    after: &[u8],
    pages: &[Page],
    marks: &[Mark],
) {
    let each = marks.iter().map(|mark| match mark {
        Mark::Highlight(mark) => asked(mark),
        _ => {
            let r = mark.bounds(&pages[mark.page()]);
            let quads = [
                r.left, r.top, r.right, r.top, r.left, r.bottom, r.right, r.bottom,
            ];
            let mut said = serde_json::to_value(mark).unwrap();
            said["quads"] = quads.to_vec().into();
            if let Mark::Comment(comment) = mark {
                said["note"] = comment.text.clone().into();
            }
            said
        }
    });
    let said = json!({
        "pages": pages.iter().map(stated).collect::<Vec<_>>(),
        "highlights": each.collect::<Vec<_>>(),
    });
    let files = [("before.pdf", before), ("after.pdf", after)];
    save(root, name, &files, &said);
}

/// The text read from each page, to compare with PDFium's.
pub fn text(root: &Path, name: &str, bytes: &[u8], pages: &[PageText]) {
    let glyph = |page: &PageText, g: &aulora_pdf::Glyph| {
        let q = g.quad;
        let corners = [q.top_left, q.top_right, q.bottom_left, q.bottom_right];
        let quad: Vec<f64> = corners.iter().flat_map(|p| [p.x, p.y]).collect();
        json!({"text": &page.text[g.start..g.end], "quad": quad})
    };
    let pages: Vec<Vec<Value>> = pages
        .iter()
        .map(|p| p.glyphs.iter().map(|g| glyph(p, g)).collect())
        .collect();
    let said = json!({"kind": "text", "pages": pages});
    save(root, name, &[("before.pdf", bytes)], &said);
}

/// A flattened copy, to look like the file it was made from.
pub fn flat(root: &Path, name: &str, before: &[u8], after: &[u8], drawn_on: &[usize], kept: usize) {
    let said = json!({"kind": "flat", "drawn_on": drawn_on, "kept": kept});
    let files = [("before.pdf", before), ("after.pdf", after)];
    save(root, name, &files, &said);
}
