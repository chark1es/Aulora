//! Workbooks that keep results they shouldn't, which the oracle must report:
//! if it misses one, its silence about the editor's own output means nothing.

use super::{DECLARATION, unzip, workbook, zip};
use workbook::{Book, S, formula, number, row, sheet};

pub struct Control {
    pub name: &'static str,
    pub before: Vec<u8>,
    pub after: Vec<u8>,
    /// The cell changed, its new value, and the cell that is then stale.
    pub input: f64,
    pub stale: &'static str,
}

/// `before` with `Data!A1` changed and every stored result left in place.
fn kept(before: &[u8], from: f64, to: f64) -> Vec<u8> {
    let name = "xl/worksheets/sheet1.xml";
    let (from, to) = (
        format!("<c r=\"A1\"><v>{from}</v></c>"),
        format!("<c r=\"A1\"><v>{to}</v></c>"),
    );
    let mut parts = unzip(before);
    let part = parts.iter_mut().find(|p| p.0 == name).unwrap();
    let text = String::from_utf8(part.1.clone()).unwrap();
    assert!(text.contains(&from));
    part.1 = text.replace(&from, &to).into_bytes();
    let parts: Vec<(&str, &[u8])> = parts.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
    zip(&parts)
}

/// Style 1 shows two decimals.
fn formatted(rows: &str) -> Vec<u8> {
    let mut book = Book::new(vec![("Data", sheet("", rows, ""))]);
    let styles = format!(
        "{DECLARATION}<styleSheet xmlns=\"{S}\"><fonts count=\"1\"><font/></fonts>\
         <fills count=\"1\"><fill/></fills><borders count=\"1\"><border/></borders>\
         <cellStyleXfs count=\"1\"><xf/></cellStyleXfs><cellXfs count=\"2\"><xf xfId=\"0\"/>\
         <xf numFmtId=\"2\" xfId=\"0\" applyNumberFormat=\"1\"/></cellXfs></styleSheet>"
    );
    let kind = format!("{}.spreadsheetml.styles+xml", super::MAIN);
    book.parts.push(("xl/styles.xml", styles));
    book.types.push(("xl/styles.xml", kind));
    book.links.push(("rId91", "styles", "styles.xml"));
    book.build()
}

/// A stale result in a plain formula and in an array formula.
fn formula_sheets() -> (String, String) {
    let plain = [row(1, &[number("A1", 1.0), formula("B1", "A1*2", 2.0)])].concat();
    let array = [
        row(
            1,
            &[
                number("A1", 1.0),
                "<c r=\"B1\"><f t=\"array\" ref=\"B1:B2\">A1:A2*2</f><v>2</v></c>".into(),
            ],
        ),
        row(2, &[number("A2", 2.0), number("B2", 4.0)]),
    ]
    .concat();
    (plain, array)
}

/// Stale results a looser comparison would pass: hidden by a number format, in
/// the tenth digit, and beside an empty stored value.
fn close_sheets() -> (String, String, String) {
    let hidden = row(
        1,
        &[
            number("A1", 1.111),
            "<c r=\"B1\" s=\"1\"><f>A1</f><v>1.111</v></c>".into(),
        ],
    );
    let close = row(
        1,
        &[
            number("A1", 100_000_000.0),
            formula("B1", "A1", 100_000_000.0),
        ],
    );
    // A formula with an empty stored number, beside a stale one.
    let empty = row(
        1,
        &[
            number("A1", 1.0),
            formula("B1", "A1*2", 2.0),
            "<c r=\"C1\"><f>A1</f><v/></c>".into(),
        ],
    );
    (hidden, close, empty)
}

pub fn controls() -> Vec<Control> {
    let (plain, array) = formula_sheets();
    let (hidden, close, empty) = close_sheets();
    let book = |rows: &str| Book::new(vec![("Data", sheet("", rows, ""))]).build();
    let control = |name, before: Vec<u8>, from, to| Control {
        after: kept(&before, from, to),
        name,
        before,
        input: to,
        stale: "B1",
    };
    vec![
        control("control-plain", book(&plain), 1.0, 3.0),
        control("control-array", book(&array), 1.0, 3.0),
        control("control-format", formatted(&hidden), 1.111, 1.112),
        control("control-close", book(&close), 100_000_000.0, 100_000_000.01),
        control("control-empty", book(&empty), 1.0, 3.0),
    ]
}
