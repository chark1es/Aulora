//! M0d XLSX: ten uncontested saves of an edited `Ridgeline-Budget.xlsx`
//! through the log. Set `AULORA_DOCUMENTS_OUT` to keep each committed download
//! for the checks in `documents/oracle/`.

mod common;
#[path = "../documents/tests/fixtures/mod.rs"]
mod fixtures;

use aulora_documents::{CellContent, CellEdit, Document, Edit, Limits, Outline};
use aulora_files::{Actor, Create, Format};
use common::*;
use fixtures::{cases, differing, part, workbook};
use serde_json::json;

const SHEETS: [&str; 2] = ["xl/worksheets/sheet1.xml", "xl/worksheets/sheet2.xml"];

/// `Costs!B7` and `Summary!B2` of a workbook, with the latter's stored result.
fn read(bytes: &[u8]) -> (CellContent, CellContent, Option<CellContent>) {
    let document =
        Document::open(aulora_documents::Format::Xlsx, bytes, Limits::default()).unwrap();
    let Outline::Sheets(sheets) = document.outline().unwrap() else {
        panic!("not a workbook");
    };
    let cell = |sheet: &str, at: &str| {
        let sheet = sheets.iter().find(|s| s.name == sheet).unwrap();
        sheet
            .cells
            .iter()
            .find(|c| c.address == at)
            .unwrap()
            .clone()
    };
    let total = cell("Summary", "B2");
    (cell("Costs", "B7").content, total.content, total.cached)
}

/// Create the budget, edit what was opened and save it over that revision.
async fn round(env: &Env, mira: &Actor, number: usize) {
    let file = format!("{:032x}", rand::random::<u128>());
    let command = Create {
        name: "Ridgeline-Budget.xlsx".into(),
        format: Format::Xlsx,
        ..new_file(mira, &file)
    };
    let original = workbook::budget();
    let created = env.files.create(mira, command, &original).await.unwrap();
    let opened = bytes(&env.files, mira, &file, created.revision).await;
    let edit = Edit::Cell(CellEdit {
        sheet: "Costs".into(),
        cell: "B7".into(),
        seen: CellContent::Number(10.0),
        content: CellContent::Number(12.0),
    });
    let document =
        Document::open(aulora_documents::Format::Xlsx, &opened, Limits::default()).unwrap();
    let done = document.apply(&[edit]).unwrap();
    let command = over(mira, &file, "edit", created.revision);
    let saved = env.files.save(mira, command, &done.bytes).await.unwrap();
    assert!(!saved.is_sibling() && saved.conflict.is_none());
    let head = env.files.head(mira, &file).await.unwrap();
    assert_eq!(head.id, saved.revision);
    assert_eq!(env.files.history(mira, &file, 0).await.unwrap().len(), 2);
    assert!(env.files.conflicts(mira, &file).await.unwrap().is_empty());
    let committed = bytes(&env.files, mira, &file, saved.revision).await;
    verify(&original, &committed, &done.bytes);
    keep(number, &original, &committed, &done.changed);
}

fn verify(original: &[u8], committed: &[u8], made: &[u8]) {
    assert_eq!(committed, made);
    assert_eq!(differing(original, committed), SHEETS);
    let formula = CellContent::Formula("Costs!B7*5".into());
    assert_eq!(read(committed), (CellContent::Number(12.0), formula, None));
    let summary = part(original, SHEETS[1]).replace("<v>50</v>", "");
    assert_eq!(part(committed, SHEETS[1]), summary);
}

fn keep(number: usize, original: &[u8], committed: &[u8], changed: &[String]) {
    let Ok(root) = std::env::var("AULORA_DOCUMENTS_OUT") else {
        return;
    };
    let said = json!({
        "probe": {"sheet": "Summary", "cell": "B2", "value": 60.0},
        "expect": {"sheet": "Costs", "cell": "B7", "value": {"n": 12.0}},
    });
    let case = cases::Case {
        kind: "xlsx",
        before: original,
        after: committed,
        changed,
        removed: &[],
        said,
    };
    cases::write(root.as_ref(), &format!("save-{number:02}"), &case);
}

#[tokio::test]
async fn ten_saves_of_the_budget_each_make_one_new_head() {
    let env = Env::new().await;
    let mira = env.actor("mira").await;
    for number in 1..=10 {
        round(&env, &mira, number).await;
    }
    let heads = env.count("SELECT count(*) FROM file_heads").await;
    let revisions = env.count("SELECT count(*) FROM file_revisions").await;
    let conflicts = env.count("SELECT count(*) FROM file_conflicts").await;
    assert_eq!((heads, revisions, conflicts), (10, 20, 0));
    env.consistent().await;
    env.drop_database().await;
}
