//! Compatibility markup can hide the one thing whose absence would allow an
//! edit. Where it might, the edit is refused or the text locked.

mod common;
mod fixtures;

use aulora_documents::{CellContent, CellEdit, Edit, Format};
use common::*;
use fixtures::workbook::{Book, formula as cell, number, row, sheet};
use fixtures::{deck, memo, part, unzip, zip};

/// `inner` as one alternative of two, the other holding nothing.
fn hidden(inner: &str) -> String {
    format!(
        "<mc:AlternateContent xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\">\
         <mc:Choice xmlns:w14=\"http://schemas.microsoft.com/office/word/2010/wordml\" Requires=\"w14\">\
         {inner}</mc:Choice><mc:Fallback/></mc:AlternateContent>"
    )
}

fn replaced(bytes: &[u8], name: &str, change: impl Fn(String) -> String) -> Vec<u8> {
    let mut parts = unzip(bytes);
    let found = parts.iter_mut().find(|p| p.0 == name).expect(name);
    let before = String::from_utf8(found.1.clone()).unwrap();
    let after = change(before.clone());
    assert_ne!(before, after, "{name} wasn't changed");
    found.1 = after.into_bytes();
    let parts: Vec<(&str, &[u8])> = parts.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
    zip(&parts)
}

/// The reason replacing the last character of the first paragraph fails.
fn word_refusal(bytes: &[u8]) -> Option<&'static str> {
    let seen = paragraphs(bytes)[0].text.clone();
    let end = seen.chars().count();
    let change = change(&seen, end - 1, end, "x");
    let edit = Edit::Word {
        paragraph: 0,
        change,
    };
    apply(Format::Docx, bytes, &[edit]).err().map(|r| r.0)
}

fn body(inner: &str) -> Vec<u8> {
    memo::with(&memo::paragraph(inner), "")
}

/// Content controls whose properties hide what restricts them.
fn hidden_controls() -> [(&'static str, Vec<u8>); 3] {
    let box14 =
        "<w14:checkbox xmlns:w14=\"http://schemas.microsoft.com/office/word/2010/wordml\"/>";
    let control = |inner: String| {
        body(&format!(
            "<w:sdt>{inner}<w:sdtContent>{}</w:sdtContent></w:sdt>",
            memo::run("b")
        ))
    };
    let properties = |inner: &str| format!("<w:sdtPr>{inner}</w:sdtPr>");
    [
        ("checkbox", control(properties(&hidden(box14)))),
        // Nothing known inside, so only the alternatives themselves tell.
        (
            "unknown control",
            control(properties(&hidden("<w14:later/>"))),
        ),
        ("properties", control(hidden(&properties(box14)))),
    ]
}

/// Changes, fields and a tracked row that only an alternative shows.
fn hidden_marks() -> [(&'static str, Vec<u8>); 5] {
    let field = |kind: &str| {
        format!(
            "<w:r>{}</w:r>",
            hidden(&format!("<w:fldChar w:fldCharType=\"{kind}\"/>"))
        )
    };
    let changed = "<w:rPrChange w:id=\"1\"><w:rPr/></w:rPrChange>";
    let row = format!(
        "<w:tbl><w:tr><w:trPr><w:del w:id=\"3\"/></w:trPr><w:tc>{}</w:tc></w:tr></w:tbl>",
        memo::paragraph(&memo::run("gone"))
    );
    let marked = format!("<w:r><w:rPr>{}</w:rPr><w:t>b</w:t></w:r>", hidden(changed));
    let properties = hidden(&format!("<w:rPr>{changed}</w:rPr>"));
    let bare = "<w:r><w:fldChar fldCharType=\"begin\"/></w:r>";
    let result = memo::run("result");
    [
        ("run change", body(&marked)),
        (
            "run properties",
            body(&format!("<w:r>{properties}<w:t>b</w:t></w:r>")),
        ),
        ("field start", body(&format!("{}{result}", field("begin")))),
        ("bare field", body(&format!("{bare}{result}"))),
        ("tracked row", memo::with(&row, "")),
    ]
}

#[test]
fn a_hidden_restriction_in_a_word_body_locks_the_text() {
    let cases = hidden_controls().into_iter().chain(hidden_marks());
    let allowed: Vec<&str> = cases
        .filter(|(_, bytes)| word_refusal(bytes).is_none())
        .map(|case| case.0)
        .collect();
    assert_eq!(allowed, Vec::<&str>::new());
}

#[test]
fn a_hidden_word_setting_still_forbids_an_edit() {
    let body = memo::paragraph(&memo::run("text"));
    let allowed: Vec<String> = [
        hidden("<w:trackRevisions/>"),
        hidden("<w:documentProtection w:edit=\"readOnly\" w:enforcement=\"1\"/>"),
        "<w:documentProtection w:edit=\"readOnly\" enforcement=\"1\"/>".into(),
        hidden("<w:writeProtection w:hash=\"c3ludGg=\"/>"),
    ]
    .into_iter()
    .filter(|settings| word_refusal(&memo::with(&body, settings)).is_none())
    .collect();
    assert_eq!(allowed, Vec::<String>::new());
    // Markup that hides nothing of the kind changes nothing.
    let other = memo::with(&body, &hidden("<w:zoom w:percent=\"90\"/>"));
    assert_eq!(word_refusal(&other), None);
}

#[test]
fn a_hidden_slide_restriction_still_holds() {
    let title = |bytes: &[u8]| {
        let edit = Edit::Slide {
            slide: 0,
            shape: 0,
            paragraph: 0,
            change: change("Ridgeline review", 0, 1, "x"),
        };
        apply(Format::Pptx, bytes, &[edit]).err().map(|r| r.0)
    };
    let guarded = deck::with(
        &deck::first_slide(),
        &hidden("<p:modifyVerifier hashData=\"c3ludGg=\"/>"),
    );
    assert_eq!(title(&guarded), Some("the presentation is protected"));
    for locks in [
        format!(
            "<p:cNvSpPr>{}</p:cNvSpPr>",
            hidden("<a:spLocks noTextEdit=\"1\"/>")
        ),
        hidden("<p:cNvSpPr><a:spLocks noTextEdit=\"1\"/></p:cNvSpPr>"),
    ] {
        let slide = deck::first_slide().replacen("<p:cNvSpPr/>", &locks, 1);
        assert_eq!(
            title(&deck::with(&slide, "")),
            Some("the shape's text is locked"),
            "{locks}"
        );
    }
}

fn sample(before: &str, rows: &str, after: &str) -> Vec<u8> {
    let mut book = Book::new(vec![("Data", sheet(before, rows, after))]);
    book.styles();
    book.shared_strings(&["shared"]);
    book.build()
}

fn refusal(bytes: &[u8], at: &str) -> Option<&'static str> {
    let edit = Edit::Cell(CellEdit {
        sheet: "Data".into(),
        cell: at.into(),
        seen: CellContent::Empty,
        content: CellContent::Number(1.0),
    });
    apply(Format::Xlsx, bytes, &[edit]).err().map(|r| r.0)
}

#[test]
fn a_hidden_sheet_restriction_still_holds() {
    let rows = row(1, &[number("A1", 1.0)]);
    let protect = "<sheetProtection sheet=\"1\"/>";
    let merge = "<mergeCell ref=\"A1:C3\"/>";
    let guarded = sample("", &rows, &hidden(protect));
    let merged = sample(
        "",
        &rows,
        &hidden(&format!("<mergeCells>{merge}</mergeCells>")),
    );
    let inner = sample(
        "",
        &rows,
        &format!("<mergeCells>{}</mergeCells>", hidden(merge)),
    );
    let plain = sample("", &rows, "");
    let reserved = replaced(&plain, "xl/workbook.xml", |x| {
        let sharing = hidden("<fileSharing reservationPassword=\"CC1A\"/>");
        x.replace("<sheets>", &format!("{sharing}<sheets>"))
    });
    // A column whose format is in doubt, on a protected sheet with style 0 unlocked.
    let columns = hidden("<cols><col min=\"2\" max=\"2\" style=\"1\"/></cols>");
    let column = replaced(&sample(&columns, &rows, protect), "xl/styles.xml", |x| {
        x.replacen(
            "<xf xfId=\"0\"/>",
            "<xf xfId=\"0\"><protection locked=\"0\"/></xf>",
            2,
        )
    });
    let formats = replaced(&sample("", &rows, protect), "xl/styles.xml", |x| {
        let unlocked = "<xf xfId=\"0\"><protection locked=\"0\"/></xf>";
        let other = hidden("<xf xfId=\"0\"/>");
        x.replace(
            "<cellXfs count=\"3\">",
            &format!("<cellXfs count=\"3\">{unlocked}{other}"),
        )
    });
    let allowed: Vec<&str> = [
        ("protection", &guarded, "A2"),
        ("merges", &merged, "B2"),
        ("merge", &inner, "B2"),
        ("sharing", &reserved, "A2"),
        ("column format", &column, "B9"),
        ("cell formats", &formats, "A2"),
    ]
    .into_iter()
    .filter(|(_, bytes, at)| refusal(bytes, at).is_none())
    .map(|case| case.0)
    .collect();
    assert_eq!(allowed, Vec::<&str>::new());
}

#[test]
fn a_part_of_a_workbook_that_cannot_be_told_refuses() {
    let rows = row(
        1,
        &[number("A1", 1.0), "<c r=\"B1\" t=\"s\"><v>0</v></c>".into()],
    );
    let plain = sample("", &rows, "");
    let in_cell = sample(
        "",
        &row(
            1,
            &[format!("<c r=\"B1\">{}<v>1</v></c>", hidden("<f>A1</f>"))],
        ),
        "",
    );
    let sheets = replaced(&plain, "xl/workbook.xml", |x| {
        x.replace(
            "</sheets>",
            &format!("{}</sheets>", hidden("<sheet name=\"X\" sheetId=\"9\"/>")),
        )
    });
    let names = replaced(&plain, "xl/workbook.xml", |x| {
        let name = hidden("<definedName name=\"N\">Data!$A$1</definedName>");
        x.replace(
            "</workbook>",
            &format!("<definedNames>{name}</definedNames></workbook>"),
        )
    });
    let strings = replaced(&plain, "xl/sharedStrings.xml", |x| {
        x.replace("<si>", &format!("{}<si>", hidden("<si><t>first</t></si>")))
    });
    let links = replaced(&plain, "xl/_rels/workbook.xml.rels", |x| {
        x.replace(
            "</Relationships>",
            &format!("{}</Relationships>", hidden("<Relationship/>")),
        )
    });
    let allowed: Vec<&str> = [
        ("cell", &in_cell),
        ("sheets", &sheets),
        ("names", &names),
        ("strings", &strings),
        ("relationships", &links),
    ]
    .into_iter()
    .filter(|(_, bytes)| refusal(bytes, "D9").is_none())
    .map(|case| case.0)
    .collect();
    assert_eq!(allowed, Vec::<&str>::new());
}

#[test]
fn a_chain_entry_that_may_be_hidden_takes_the_chain() {
    let rows = row(1, &[number("A1", 1.0), cell("B1", "A1*2", 2.0)]);
    let chain = format!(
        "<calcChain xmlns=\"{}\">{}</calcChain>",
        fixtures::workbook::S,
        hidden("<c r=\"B1\" i=\"1\"/>")
    );
    let mut book = Book::new(vec![("Data", sheet("", &rows, ""))]);
    book.parts.push(("xl/calcChain.xml", chain));
    let kind = format!("{}.spreadsheetml.calcChain+xml", fixtures::MAIN);
    book.types.push(("xl/calcChain.xml", kind));
    book.links.push(("rId60", "calcChain", "calcChain.xml"));
    let bytes = book.build();
    let edit = set(&bytes, "Data", "B1", CellContent::Number(5.0));
    let done = apply(Format::Xlsx, &bytes, &[edit]).unwrap();
    assert_eq!(done.removed, ["xl/calcChain.xml"]);
    assert!(!part(&done.bytes, "xl/_rels/workbook.xml.rels").contains("calcChain"));
}
