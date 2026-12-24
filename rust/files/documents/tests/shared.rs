//! Shared formulas: a child is stated only when there is one way to read the
//! master, and the statements are checked against LibreOffice's.

mod common;
mod fixtures;

use aulora_documents::CellContent;
use common::*;
use fixtures::shared::{self, book, formulas};
use rand::{SeedableRng, rngs::StdRng};

/// What the child below a master of `text` is said to hold.
fn child(text: &str) -> CellContent {
    let bytes = book(&[text.to_owned()]);
    content(&bytes, "F", "J2")
}

#[test]
fn a_reference_that_reads_two_ways_leaves_the_child_unread() {
    let doubtful = [
        "SUM(Data!A1:Data!A2)",
        "SUM(Data!A1:'Data'!A2)",
        "SUM('Data'!A1:Data!A2)",
        "SUM(A1:Data!A2)",
        "LOG10 (A1)",
        "Q1:Q3!A1",
        "SUM(Data:Q3!A1)",
        "Q1!A1",
        "SUM(A:B:C)",
        "SUM(1:INDEX(A1:A3,2))",
        "SUM(tax:net)",
        "SUM(A1 :B2)",
        "SUM(A1: B2)",
        "abc1(A1)",
    ];
    let stated: Vec<String> = doubtful
        .iter()
        .map(|f| (f, child(f)))
        .filter(|(_, got)| *got != CellContent::Unreadable)
        .map(|(f, got)| format!("{f}: {got:?}"))
        .collect();
    assert_eq!(stated, Vec::<String>::new());
}

#[test]
fn a_reference_that_reads_one_way_is_stated() {
    for (master, below) in [
        ("LOG10(A1)+SUM(A:B,1:2)", "LOG10(A2)+SUM(A:B,2:3)"),
        ("SUM(Data:Calc!A1)", "SUM(Data:Calc!A2)"),
        ("'Q1'!A1+'Q1:Q3'!B2", "'Q1'!A2+'Q1:Q3'!B3"),
        ("SUM(Data!A1:B2)", "SUM(Data!A2:B3)"),
        ("SUM($A$1:INDEX(A1:A3,2))", "SUM($A$1:INDEX(A2:A4,2))"),
        ("SUM(A1 B1:B3)", "SUM(A2 B2:B4)"),
        ("SUM( A1 , B1 )", "SUM( A2 , B2 )"),
    ] {
        assert_eq!(child(master), formula(below), "{master}");
    }
}

/// Writes the masters shared, and every cell as the editor states it, for
/// `oracle/shared.py` to have LibreOffice compare.
#[test]
#[ignore = "writes to AULORA_DOCUMENTS_OUT"]
fn write_shared_case() {
    let root = std::env::var("AULORA_DOCUMENTS_OUT").expect("AULORA_DOCUMENTS_OUT");
    let masters = formulas(&mut StdRng::seed_from_u64(11), 600);
    shared::write_case(&std::path::PathBuf::from(root), &masters, |bytes| {
        sheets(bytes).swap_remove(0).cells
    });
}
