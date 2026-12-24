//! Every accepted Office file: a no-op must return it byte for byte, and an
//! edit of the first target that takes one is written out for the checks in
//! `oracle/`, which share no code with the editor.

use super::{declared, paths};
use crate::{
    Applied, CellContent, CellEdit, Document, Edit, Format, Limits, Outline, Paragraph, TextChange,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Instant,
};

/// Edits tried on one file before it counts as having no target.
const TRIES: usize = 30;
const NEW: &str = "Qz7";
/// File names shown beside each line of the table.
const EXAMPLES: usize = 10;

/// An edit to try and what the independent check should then find.
struct Target {
    edit: Edit,
    expect: Value,
}

fn text_target(paragraph: &Paragraph, edit: impl Fn(TextChange) -> Edit) -> Option<Target> {
    let locked = |at| {
        paragraph
            .locked
            .iter()
            .any(|l| (l.start..l.end).contains(&at))
    };
    let (at, _) = paragraph
        .text
        .chars()
        .enumerate()
        .find(|(at, c)| !c.is_whitespace() && !locked(*at))?;
    let change = TextChange {
        seen: paragraph.text.clone(),
        start: at,
        end: at + 1,
        text: NEW.into(),
    };
    Some(Target {
        edit: edit(change),
        expect: json!({"text": NEW}),
    })
}

fn cell_target(sheet: &str, cell: &str, seen: CellContent, content: CellContent) -> Target {
    let value = match &content {
        CellContent::Number(n) => json!({ "n": n }),
        _ => json!({ "s": NEW }),
    };
    let expect = json!({"sheet": sheet, "cell": cell, "value": value});
    let edit = Edit::Cell(CellEdit {
        sheet: sheet.into(),
        cell: cell.into(),
        seen,
        content,
    });
    Target { edit, expect }
}

/// Numbers first, then text, then a blank workbook's first cell.
fn cell_targets(sheets: &[crate::Sheet]) -> Vec<Target> {
    let cells = || {
        sheets
            .iter()
            .flat_map(|s| s.cells.iter().map(move |c| (s, c)))
    };
    let numbers = cells().filter_map(|(sheet, cell)| match cell.content {
        CellContent::Number(n) => {
            let more = if n + 1.0 == n { 7.0 } else { n + 1.0 };
            let to = CellContent::Number(more);
            Some(cell_target(
                &sheet.name,
                &cell.address,
                cell.content.clone(),
                to,
            ))
        }
        _ => None,
    });
    let texts = cells().filter_map(|(sheet, cell)| match &cell.content {
        CellContent::Text(_) => {
            let to = CellContent::Text(NEW.into());
            Some(cell_target(
                &sheet.name,
                &cell.address,
                cell.content.clone(),
                to,
            ))
        }
        _ => None,
    });
    let mut found: Vec<Target> = numbers.take(TRIES).chain(texts.take(TRIES)).collect();
    // Far enough out to be free in any workbook here that has no constants.
    if found.is_empty()
        && let Some(sheet) = sheets.first()
    {
        let to = CellContent::Text(NEW.into());
        found.push(cell_target(&sheet.name, "Z999", CellContent::Empty, to));
    }
    found
}

fn targets(outline: &Outline) -> Vec<Target> {
    match outline {
        Outline::Word(paragraphs) => {
            let each = paragraphs.iter().enumerate();
            let each = each.filter_map(|(paragraph, p)| {
                text_target(p, |change| Edit::Word { paragraph, change })
            });
            each.take(TRIES).collect()
        }
        Outline::Slides(slides) => {
            let mut found = Vec::new();
            for (slide, s) in slides.iter().enumerate() {
                for (shape, sh) in s.shapes.iter().enumerate() {
                    for (paragraph, p) in sh.paragraphs.iter().enumerate() {
                        found.extend(text_target(p, |change| Edit::Slide {
                            slide,
                            shape,
                            paragraph,
                            change,
                        }));
                    }
                }
            }
            found.truncate(TRIES);
            found
        }
        Outline::Sheets(sheets) => cell_targets(sheets),
    }
}

#[derive(Default)]
struct Tally {
    /// How many files each thing happened to, by kind of file.
    counts: BTreeMap<(&'static str, String), usize>,
    examples: BTreeMap<(&'static str, String), Vec<String>>,
}

impl Tally {
    fn count(&mut self, kind: &'static str, what: String, path: &str) {
        let examples = self.examples.entry((kind, what.clone())).or_default();
        if examples.len() < EXAMPLES {
            examples.push(path.rsplit('/').next().unwrap_or(path).to_owned());
        }
        *self.counts.entry((kind, what)).or_default() += 1;
    }
}

/// Try the targets in turn. The first that applies, and every reason met.
fn try_targets(
    document: &Document,
    targets: Vec<Target>,
) -> (Option<(Applied, Value)>, Vec<&'static str>) {
    let mut met = Vec::new();
    for target in targets.into_iter().take(TRIES) {
        match document.apply(&[target.edit]) {
            Ok(done) => return (Some((done, target.expect)), met),
            Err(refusal) => met.push(refusal.0),
        }
    }
    (None, met)
}

fn keep(root: &Path, number: usize, format: Format, before: &[u8], done: &Applied, expect: Value) {
    let folder = root.join(format!("{number:04}"));
    std::fs::create_dir_all(&folder).expect("case folder");
    let kind = format.as_str();
    std::fs::write(folder.join(format!("before.{kind}")), before).expect("before");
    std::fs::write(folder.join(format!("after.{kind}")), &done.bytes).expect("after");
    let case = json!({
        "kind": kind,
        "before": format!("before.{kind}"),
        "after": format!("after.{kind}"),
        "changed": done.changed,
        "removed": done.removed,
        "expect": expect,
    });
    std::fs::write(folder.join("case.json"), case.to_string()).expect("case.json");
}

fn one(tally: &mut Tally, root: &Path, number: usize, path: &str, format: Format, bytes: &[u8]) {
    let kind = format.as_str();
    let document = match Document::open(format, bytes, Limits::default()) {
        Ok(document) => document,
        Err(refusal) => return tally.count(kind, format!("open: {refusal}"), path),
    };
    let unchanged = document.apply(&[]).expect("a no-op is never refused");
    assert_eq!(unchanged.bytes, bytes, "a no-op changed {path}");
    let outline = match document.outline() {
        Ok(outline) => outline,
        Err(refusal) => return tally.count(kind, format!("read: {refusal}"), path),
    };
    let found = targets(&outline);
    if found.is_empty() {
        return tally.count(kind, "nothing to edit".into(), path);
    }
    let (done, met) = try_targets(&document, found);
    match done {
        Some((done, expect)) => {
            keep(root, number, format, bytes, &done, expect);
            tally.count(kind, "edited".into(), path);
            if let Some(first) = met.first() {
                tally.count(kind, format!("  first target refused: {first}"), path);
            }
        }
        None => tally.count(kind, format!("refused: {}", met[0]), path),
    }
}

fn independent(root: &Path) {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("oracle/compare.py");
    let status = std::process::Command::new("python3")
        .arg("-I")
        .arg(script)
        .arg(root)
        .status()
        .expect("python3");
    assert!(status.success(), "the independent check failed");
}

#[test]
#[ignore = "needs AULORA_FILES_CORPUS and AULORA_DOCUMENTS_OUT"]
fn edit_the_corpus() {
    let root = std::env::var("AULORA_DOCUMENTS_OUT").expect("AULORA_DOCUMENTS_OUT");
    let root = PathBuf::from(root);
    let (mut tally, mut panicked, mut slowest) = (Tally::default(), Vec::new(), (0, String::new()));
    for (number, path) in paths().lines().filter(|l| !l.is_empty()).enumerate() {
        let Some(format) = declared(path).filter(|f| *f != Format::Pdf) else {
            continue;
        };
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        if format.check(&bytes).is_err() {
            continue;
        }
        let started = Instant::now();
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            one(&mut tally, &root, number, path, format, &bytes);
        }));
        if ran.is_err() {
            panicked.push(path.to_owned());
        }
        let took = started.elapsed().as_millis();
        if took > slowest.0 {
            slowest = (took, path.to_owned());
        }
    }
    for ((kind, what), count) in &tally.counts {
        let example = tally.examples[&(*kind, what.clone())].join(" ");
        println!("{kind}\t{count}\t{what}\t{example}");
    }
    println!("slowest: {} ms {}", slowest.0, slowest.1);
    assert!(panicked.is_empty(), "panicked: {panicked:#?}");
    independent(&root);
}
