//! Workbooks of shared formulas, each a master with children down and across.

use super::workbook::{Book, number, row, sheet};
use aulora_documents::{Cell, CellContent};
use rand::{Rng, rngs::StdRng};
use std::{collections::HashMap, path::Path};

/// Each master fills this many rows and columns, from column `J`.
const SIDE: usize = 3;
const COLUMNS: [char; SIDE] = ['J', 'K', 'L'];

const ATOMS: [&str; 34] = [
    "A1",
    "$A1",
    "A$1",
    "$B$2",
    "B2",
    "A1:B2",
    "A:A",
    "A:B",
    "1:2",
    "$1:2",
    "Data!A1",
    "'Data'!B1",
    "Data!A1:B2",
    "Data!A1:Data!A2",
    "Data!A1:'Data'!A2",
    "'Data'!A1:Data!B2",
    "A1:Data!A2",
    "Data:Q3!A1",
    "'Data:Q3'!B2",
    "Q1!A1",
    "'Q1'!A2",
    "Q1:Q3!A1",
    "tax",
    "net",
    "tax:net",
    "abc",
    "LOG10(A1)",
    "LOG10 (B1)",
    "A1:INDEX(A1:C3,2,2)",
    "A:B:C",
    "A1 :B2",
    "A1: B2",
    "\"A1\"",
    "2",
];

/// Random formulas over references, many of them awkward.
pub fn formulas(random: &mut StdRng, count: usize) -> Vec<String> {
    let pick = |random: &mut StdRng| ATOMS[random.random_range(0..ATOMS.len())];
    let term = |random: &mut StdRng| match random.random_range(0..8) {
        0 => format!("SUM({},{})", pick(random), pick(random)),
        1 => format!("SUM( {} )", pick(random)),
        2 => format!("SUM({} {})", pick(random), pick(random)),
        _ => pick(random).to_owned(),
    };
    (0..count)
        .map(|_| {
            let mut made = term(random);
            for _ in 0..random.random_range(0..3) {
                let operator = ["+", "-", "*", "&"][random.random_range(0..4)];
                made = format!("{made}{operator}{}", term(random));
            }
            made
        })
        .collect()
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// Numbers that differ from cell to cell and sheet to sheet.
fn values(row_number: usize, sheet: usize) -> Vec<String> {
    ('A'..='F')
        .enumerate()
        .map(|(col, letter)| {
            let value = sheet * 1000 + row_number * 10 + col + 1;
            number(&format!("{letter}{row_number}"), value as f64)
        })
        .collect()
}

/// Sheet `F` with these cells beside its numbers, and the sheets it reads.
fn workbook(rows: usize, cell: impl Fn(usize, usize) -> Option<String>) -> Vec<u8> {
    let filled: String = (1..=rows.max(8))
        .map(|at| {
            let mut cells = if at <= 8 { values(at, 0) } else { Vec::new() };
            cells.extend((0..SIDE).filter_map(|across| cell(at, across)));
            row(at as u32, &cells)
        })
        .collect();
    let data = |index| {
        let rows: String = (1..=8)
            .map(|at| row(at as u32, &values(at, index)))
            .collect();
        sheet("", &rows, "")
    };
    let mut book = Book::new(vec![
        ("F", sheet("", &filled, "")),
        ("Data", data(1)),
        ("Q1", data(2)),
        ("Q3", data(3)),
    ]);
    book.workbook = "<definedNames><definedName name=\"tax\">Data!$A$1</definedName>\
        <definedName name=\"net\">Data!$B$2</definedName>\
        <definedName name=\"abc\">Data!$C$3</definedName></definedNames>"
        .into();
    book.build()
}

/// The master of formula `n` stands at `J{n * 3 + 1}`.
pub fn book(masters: &[String]) -> Vec<u8> {
    workbook(masters.len() * SIDE, |at, across| {
        let (group, down) = ((at - 1) / SIDE, (at - 1) % SIDE);
        let master = masters.get(group)?;
        let name = format!("{}{at}", COLUMNS[across]);
        let formula = if (down, across) == (0, 0) {
            let last = at + SIDE - 1;
            let text = escaped(master);
            format!("<f t=\"shared\" si=\"{group}\" ref=\"J{at}:L{last}\">{text}</f>")
        } else {
            format!("<f t=\"shared\" si=\"{group}\"/>")
        };
        Some(format!("<c r=\"{name}\">{formula}</c>"))
    })
}

/// `shared.xlsx`, and `plain.xlsx` holding each cell as `read` states it. The
/// first few statements are spoiled, as controls that must be reported.
pub fn write_case(root: &Path, masters: &[String], read: impl Fn(&[u8]) -> Vec<Cell>) {
    let shared = book(masters);
    let stated: HashMap<String, String> = read(&shared)
        .into_iter()
        .filter_map(|cell| match cell.content {
            CellContent::Formula(text) => Some((cell.address, text)),
            _ => None,
        })
        .collect();
    let mut compared: Vec<&String> = stated.keys().filter(|a| a.starts_with(COLUMNS)).collect();
    compared.sort();
    let controls: Vec<&String> = compared.iter().take(3).copied().collect();
    let plain = workbook(masters.len() * SIDE, |at, across| {
        let name = format!("{}{at}", COLUMNS[across]);
        let mut text = stated.get(&name)?.clone();
        if controls.contains(&&name) {
            text += "+1";
        }
        Some(format!("<c r=\"{name}\"><f>{}</f></c>", escaped(&text)))
    });
    let folder = root.join("shared");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("shared.xlsx"), shared).unwrap();
    std::fs::write(folder.join("plain.xlsx"), plain).unwrap();
    let case = serde_json::json!({"kind": "shared", "file": "shared.xlsx",
        "plain": "plain.xlsx", "cells": compared, "controls": controls,
        "unread": masters.len() * SIDE * SIDE - compared.len()});
    std::fs::write(folder.join("parse.json"), case.to_string()).unwrap();
}
