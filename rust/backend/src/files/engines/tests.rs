//! The wire's words against the engines', and the worker process when it goes wrong.
use super::*;
use aulora_api::documents::{
    Align, Block, CellContent, CellFormat, CellResult, Content, Geometry, GridEdit, Horizontal,
    Line, Lined, ListItem, ListKind, Mark, Paint, Point, Quad, SheetEdit, SlideEdit, TextEdit,
    TextFormat, WordEdit,
};

/// What a view holds, joined from its parts.
fn seen(format: Format, kind: TextKind, bytes: &[u8]) -> Content {
    let parts = view::view(format, kind, bytes).unwrap();
    let mut parts = parts
        .iter()
        .map(|part| serde_json::from_slice::<Content>(part).unwrap());
    let mut all = parts.next().unwrap();
    for part in parts {
        assert!(all.join(part));
    }
    all
}

fn made(
    format: Format,
    base: &[u8],
    head: Option<&[u8]>,
    edits: Edits,
) -> Result<Vec<u8>, Refusal> {
    change::change(format, base, head, edits, "Mira", 0).map(|done| done.bytes)
}

fn typing(paragraph: usize, seen: &str, start: usize, new: &str) -> WordEdit {
    WordEdit::Type {
        paragraph,
        seen: seen.into(),
        start,
        end: seen.chars().count(),
        new: new.into(),
    }
}

/// Goes to the engine's type and back without losing anything.
fn same<Wire, Engine>(edits: Vec<Wire>)
where
    Wire: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug,
    Engine: Serialize + DeserializeOwned,
{
    for edit in edits {
        let engine: Engine = from_wire(&edit).unwrap_or_else(|_| panic!("{edit:?}"));
        assert_eq!(to_wire::<Wire>(&engine).unwrap(), edit);
    }
}

fn look() -> TextFormat {
    TextFormat {
        bold: Some(true),
        italic: Some(false),
        underline: Some(true),
        strike: Some(true),
        size: Some(40),
        color: Some("C00000".into()),
        font: Some("Serif".into()),
    }
}

#[test]
fn every_change_of_a_document_reaches_the_engine_whole() {
    let seen = String::from("text");
    let (paragraph, table) = (1, 2);
    same::<WordEdit, aulora_documents::WordEdit>(vec![
        WordEdit::FormatText {
            paragraph,
            seen: seen.clone(),
            start: 1,
            end: 2,
            format: look(),
            clear: true,
        },
        WordEdit::Link {
            paragraph,
            seen: seen.clone(),
            start: 1,
            end: 2,
            target: "https://example.org".into(),
        },
        WordEdit::FormatParagraph {
            paragraph,
            seen: seen.clone(),
            style: Some("Title".into()),
            align: Some(Align::Justify),
            list: Some(ListItem {
                kind: ListKind::Bullet,
                level: 3,
            }),
            no_list: true,
        },
        WordEdit::SplitParagraph {
            paragraph,
            seen: seen.clone(),
            at: 2,
        },
        WordEdit::JoinParagraphs {
            paragraph,
            seen: seen.clone(),
        },
        WordEdit::RemoveParagraph {
            paragraph,
            seen: seen.clone(),
        },
        WordEdit::InsertTable {
            paragraph,
            seen,
            rows: 2,
            columns: 3,
        },
        WordEdit::InsertRow {
            table,
            seen: 4,
            row: 1,
        },
        WordEdit::RemoveRow {
            table,
            seen: 4,
            row: 1,
        },
        WordEdit::InsertColumn {
            table,
            seen: 4,
            column: 1,
        },
        WordEdit::RemoveColumn {
            table,
            seen: 4,
            column: 1,
        },
    ]);
}

#[test]
fn every_change_of_a_workbook_reaches_the_engine_whole() {
    let sheet = || String::from("Data");
    let format = CellFormat {
        number: Some("0.00".into()),
        bold: Some(true),
        italic: Some(true),
        underline: Some(false),
        strike: Some(true),
        size: Some(12.5),
        color: Some("C00000".into()),
        font: Some("Serif".into()),
        fill: Some(String::new()),
        align: Some(Horizontal::General),
        wrap: Some(true),
    };
    same::<SheetEdit, aulora_documents::SheetEdit>(vec![
        SheetEdit::FormatCells {
            sheet: sheet(),
            range: "A1:B2".into(),
            format,
        },
        SheetEdit::SetColumnWidth {
            sheet: sheet(),
            columns: "A:B".into(),
            width: Some(9.5),
        },
        SheetEdit::SetRowHeight {
            sheet: sheet(),
            rows: "1:2".into(),
            height: None,
        },
        SheetEdit::InsertRows {
            sheet: sheet(),
            rows: "1".into(),
        },
        SheetEdit::RemoveRows {
            sheet: sheet(),
            rows: "1".into(),
        },
        SheetEdit::InsertColumns {
            sheet: sheet(),
            columns: "A".into(),
        },
        SheetEdit::RemoveColumns {
            sheet: sheet(),
            columns: "A".into(),
        },
        SheetEdit::MergeCells {
            sheet: sheet(),
            range: "A1:B2".into(),
        },
        SheetEdit::UnmergeCells {
            sheet: sheet(),
            range: "A1:B2".into(),
        },
        SheetEdit::AddSheet {
            name: "New".into(),
            at: 1,
        },
        SheetEdit::RenameSheet {
            sheet: sheet(),
            name: "New".into(),
        },
        SheetEdit::MoveSheet {
            sheet: sheet(),
            to: 1,
        },
        SheetEdit::RemoveSheet { sheet: sheet() },
    ]);
    same::<CellContent, aulora_documents::CellContent>(vec![
        CellContent::Empty,
        CellContent::Number(0.1 + 0.2),
        CellContent::Text("a".into()),
        CellContent::Bool(true),
        CellContent::Formula("A1".into()),
        CellContent::Unreadable,
        CellContent::Error("#N/A".into()),
    ]);
}

#[test]
fn every_change_of_a_presentation_reaches_the_engine_whole() {
    let seen = String::from("text");
    let (slide, text, paragraph) = (1, 2, 3);
    let place = Geometry {
        x: 1,
        y: -2,
        width: 3,
        height: 4,
        rotation: 5,
        flip_horizontal: true,
        flip_vertical: false,
    };
    same::<SlideEdit, aulora_documents::SlideEdit>(vec![
        SlideEdit::MoveSlide {
            seen: 3,
            from: 1,
            to: 2,
        },
        SlideEdit::AddSlide {
            seen: 3,
            at: 1,
            layout: 2,
        },
        SlideEdit::DuplicateSlide { seen: 3, slide },
        SlideEdit::RemoveSlide { seen: 3, slide },
        SlideEdit::PlaceShape {
            slide,
            shape: 9,
            seen: None,
            geometry: place,
        },
        SlideEdit::StyleShape {
            slide,
            shape: 9,
            fill: Some(Paint::None),
            line: Some(Line {
                paint: Some(Paint::Solid {
                    color: "C00000".into(),
                }),
                width: Some(5),
            }),
        },
        SlideEdit::FormatText {
            slide,
            text,
            paragraph,
            seen: seen.clone(),
            start: 1,
            end: 2,
            format: look(),
            clear: true,
        },
        SlideEdit::FormatParagraph {
            slide,
            text,
            paragraph,
            seen: seen.clone(),
            align: Some(Align::Center),
            level: Some(2),
            list: Some(ListKind::Number),
            no_list: true,
        },
        SlideEdit::SplitParagraph {
            slide,
            text,
            paragraph,
            seen: seen.clone(),
            at: 1,
        },
        SlideEdit::JoinParagraphs {
            slide,
            text,
            paragraph,
            seen,
        },
    ]);
}

/// A document of these paragraphs.
fn document(texts: &[&str]) -> Vec<u8> {
    let mut steps = Vec::new();
    for (at, text) in texts.iter().enumerate() {
        if !text.is_empty() {
            steps.push(typing(at, "", 0, text));
        }
        if at + 1 < texts.len() {
            steps.push(WordEdit::SplitParagraph {
                paragraph: at,
                seen: (*text).into(),
                at: text.chars().count(),
            });
        }
    }
    let blank = blank(Format::Docx).unwrap();
    made(Format::Docx, &blank, None, Edits::Word(steps)).unwrap()
}

fn paragraphs(bytes: &[u8]) -> Vec<String> {
    let Content::Word(word) = seen(Format::Docx, TextKind::Text, bytes) else {
        panic!("not Word");
    };
    let each = word.blocks.into_iter().filter_map(|block| match block {
        Block::Paragraph(paragraph) => Some(paragraph.text),
        _ => None,
    });
    each.collect()
}

#[test]
fn an_old_edit_follows_its_paragraph_or_is_moved() {
    let base = document(&["one", "", "two", "", "three"]);
    assert_eq!(paragraphs(&base), ["one", "", "two", "", "three"]);
    // Somebody puts a line in front, and changes the last one.
    let theirs = vec![
        WordEdit::SplitParagraph {
            paragraph: 0,
            seen: "one".into(),
            at: 0,
        },
        typing(0, "", 0, "zero"),
        typing(5, "three", 0, "drei"),
    ];
    let head = made(Format::Docx, &base, None, Edits::Word(theirs)).unwrap();
    assert_eq!(paragraphs(&head), ["zero", "one", "", "two", "", "drei"]);
    let edit = |steps| made(Format::Docx, &base, Some(&head), Edits::Word(steps));
    // Each step counts places as the one before it left them.
    let steps = vec![
        typing(2, "two", 3, " and more"),
        WordEdit::RemoveParagraph {
            paragraph: 1,
            seen: String::new(),
        },
        WordEdit::FormatText {
            paragraph: 1,
            seen: "two and more".into(),
            start: 0,
            end: 3,
            format: look(),
            clear: false,
        },
    ];
    let done = edit(steps).unwrap();
    assert_eq!(
        paragraphs(&done),
        ["zero", "one", "two and more", "", "drei"]
    );
    let gone = edit(vec![typing(4, "three", 0, "trois")]).unwrap_err();
    assert!(matches!(gone, Refusal::Moved(_)));
    // What was wrong from the start isn't blamed on somebody else.
    let wrong = edit(vec![typing(4, "four", 0, "x")]).unwrap_err();
    assert!(matches!(wrong, Refusal::No(_)));
}

/// The engine's view turns into the wire's without losing anything of a table, a list or
/// a look.
#[test]
fn a_view_shows_what_was_changed() {
    let base = document(&["one", "two"]);
    let steps = vec![
        WordEdit::FormatText {
            paragraph: 0,
            seen: "one".into(),
            start: 1,
            end: 2,
            format: look(),
            clear: false,
        },
        WordEdit::FormatParagraph {
            paragraph: 0,
            seen: "one".into(),
            style: Some("Heading1".into()),
            align: Some(Align::Center),
            list: Some(ListItem {
                kind: ListKind::Number,
                level: 1,
            }),
            no_list: false,
        },
        WordEdit::InsertTable {
            paragraph: 0,
            seen: "one".into(),
            rows: 2,
            columns: 3,
        },
    ];
    let made = made(Format::Docx, &base, None, Edits::Word(steps)).unwrap();
    let Content::Word(word) = seen(Format::Docx, TextKind::Text, &made) else {
        panic!("not Word");
    };
    let [Block::Paragraph(first), Block::Table(table), ..] = &word.blocks[..] else {
        panic!("{:?}", word.blocks);
    };
    assert_eq!(first.style.as_deref(), Some("Heading1"));
    assert_eq!(first.align, Some(Align::Center));
    assert_eq!(first.list.map(|item| item.level), Some(1));
    let run = first.runs.iter().find(|run| run.start == 1).unwrap();
    assert_eq!((run.end, &run.format), (2, &look()));
    let row = &table.rows[1];
    assert_eq!((table.index, table.rows.len(), row.cells.len()), (0, 2, 3));
    let heading = word.styles.iter().find(|style| style.id == "Heading1");
    let heading = heading.unwrap();
    assert_eq!(heading.heading, Some(1));
    assert_eq!(heading.based_on.as_deref(), Some("Normal"));
}

fn set(cell: &str, seen: CellContent, content: CellContent) -> SheetEdit {
    SheetEdit::Set {
        sheet: "Sheet1".into(),
        cell: cell.into(),
        seen,
        content,
        number: None,
    }
}

fn number(n: f64) -> CellContent {
    CellContent::Number(n)
}

fn formula(text: &str) -> CellContent {
    CellContent::Formula(text.into())
}

fn cells(bytes: &[u8]) -> Vec<(String, CellContent, Option<CellResult>)> {
    let Content::Workbook(book) = seen(Format::Xlsx, TextKind::Text, bytes) else {
        panic!("not a workbook");
    };
    let all = book.cells.into_iter().flat_map(|part| part.cells);
    all.map(|cell| (cell.at, cell.holds, cell.result)).collect()
}

#[test]
fn a_view_says_what_a_formula_gives_and_what_cannot_be_told() {
    let blank = blank(Format::Xlsx).unwrap();
    let steps = vec![
        set("A1", CellContent::Empty, number(0.1)),
        set("A2", CellContent::Empty, number(0.2)),
        set("B1", CellContent::Empty, formula("A1+A2")),
        set("B2", CellContent::Empty, formula("TRUE&\"a\"")),
        set("B3", CellContent::Empty, formula("IF(\"1\",1,2)")),
    ];
    let book = made(Format::Xlsx, &blank, None, Edits::Workbook(steps)).unwrap();
    let found = cells(&book);
    let result = |at: &str| found.iter().find(|cell| cell.0 == at).unwrap().2.clone();
    assert_eq!(result("A1"), None);
    let known = |value| CellResult::Known {
        value,
        differs: Vec::new(),
    };
    assert_eq!(result("B1"), Some(known(number(0.1 + 0.2))));
    let Some(CellResult::Known { value, differs }) = result("B2") else {
        panic!("not known");
    };
    assert_eq!(value, CellContent::Text("TRUEa".into()));
    assert_eq!(differs.len(), 1);
    assert!(matches!(result("B3"), Some(CellResult::Unknown { why }) if !why.is_empty()));
}

#[test]
fn an_old_edit_of_a_cell_stays_out_of_a_sheet_that_shifted() {
    let blank = blank(Format::Xlsx).unwrap();
    let start = vec![
        set("A1", CellContent::Empty, number(1.0)),
        set("A2", CellContent::Empty, number(2.0)),
        set("A3", CellContent::Empty, number(3.0)),
    ];
    let base = made(Format::Xlsx, &blank, None, Edits::Workbook(start)).unwrap();
    let after = |edits| made(Format::Xlsx, &base, None, Edits::Workbook(edits)).unwrap();
    let mine = |head: &[u8], edits| {
        let edits = Edits::Workbook(edits);
        made(Format::Xlsx, &base, Some(head), edits).map(|bytes| cells(&bytes))
    };
    let head = after(vec![set("A2", number(2.0), number(20.0))]);
    let done = mine(&head, vec![set("B5", CellContent::Empty, number(5.0))]).unwrap();
    let held: Vec<_> = done.iter().map(|cell| cell.1.clone()).collect();
    assert_eq!(held, [number(1.0), number(20.0), number(3.0), number(5.0)]);
    let moved = |answer: Result<Vec<_>, Refusal>| matches!(answer, Err(Refusal::Moved(_)));
    // The same cell, and a row that holds what somebody has just written.
    assert!(moved(mine(
        &head,
        vec![set("A2", number(2.0), number(0.0))]
    )));
    let remove = |rows: &str| SheetEdit::RemoveRows {
        sheet: "Sheet1".into(),
        rows: rows.into(),
    };
    assert!(moved(mine(&head, vec![remove("2")])));
    assert!(mine(&head, vec![remove("3")]).is_ok());
    // An empty cell looks the same everywhere, so only the rows around it can tell.
    let shifted = after(vec![SheetEdit::InsertRows {
        sheet: "Sheet1".into(),
        rows: "1".into(),
    }]);
    let blank_cell = || vec![set("B2", CellContent::Empty, number(5.0))];
    assert!(moved(mine(&shifted, blank_cell())));
    let renamed = after(vec![SheetEdit::RenameSheet {
        sheet: "Sheet1".into(),
        name: "Other".into(),
    }]);
    assert!(moved(mine(&renamed, blank_cell())));
}

#[test]
fn an_old_edit_follows_its_slide() {
    let blank = blank(Format::Pptx).unwrap();
    let write = |slide, new: &str| SlideEdit::Type {
        slide,
        text: 0,
        paragraph: 0,
        seen: String::new(),
        start: 0,
        end: 0,
        new: new.into(),
    };
    let add = |seen, at| SlideEdit::AddSlide {
        seen,
        at,
        layout: 1,
    };
    let start = vec![write(0, "First"), add(1, 1), write(1, "Second")];
    let base = made(Format::Pptx, &blank, None, Edits::Deck(start)).unwrap();
    let head = vec![add(2, 0), write(0, "New")];
    let head = made(Format::Pptx, &base, None, Edits::Deck(head)).unwrap();
    let edit = |steps| made(Format::Pptx, &base, Some(&head), Edits::Deck(steps));
    let titles = |bytes: &[u8]| -> Vec<String> {
        let Content::Deck(deck) = seen(Format::Pptx, TextKind::Text, bytes) else {
            panic!("not a deck");
        };
        let slides = deck.slides.iter();
        slides
            .map(|s| s.shapes[0].paragraphs[0].text.clone())
            .collect()
    };
    let more = SlideEdit::Type {
        slide: 1,
        text: 0,
        paragraph: 0,
        seen: "Second".into(),
        start: 6,
        end: 6,
        new: " one".into(),
    };
    let done = edit(vec![more, add(2, 2)]).unwrap();
    assert_eq!(titles(&done), ["New", "First", "Second one", ""]);
    let removed = edit(vec![SlideEdit::RemoveSlide { seen: 2, slide: 0 }]).unwrap();
    assert_eq!(titles(&removed), ["New", "Second"]);
}

/// An empty file with its parts changed, by their names, and another one put in.
fn rewritten(
    format: Format,
    change: impl Fn(&str, String) -> String,
    more: Option<(&str, &[u8])>,
) -> Vec<u8> {
    altered(blank(format).unwrap(), change, more)
}

/// The same with any file.
fn altered(
    file: Vec<u8>,
    change: impl Fn(&str, String) -> String,
    more: Option<(&str, &[u8])>,
) -> Vec<u8> {
    use std::io::{Cursor, Read as _, Write as _};
    use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};
    let mut old = ZipArchive::new(Cursor::new(file)).unwrap();
    let mut new = ZipWriter::new(Cursor::new(Vec::new()));
    let mut put = |name: &str, bytes: &[u8]| {
        new.start_file(name, SimpleFileOptions::default()).unwrap();
        new.write_all(bytes).unwrap();
    };
    for at in 0..old.len() {
        let mut entry = old.by_index(at).unwrap();
        let (name, mut text) = (entry.name().unwrap().into_owned(), String::new());
        entry.read_to_string(&mut text).unwrap();
        put(&name, change(&name, text).as_bytes());
    }
    if let Some((name, bytes)) = more {
        put(name, bytes);
    }
    new.finish().unwrap().into_inner()
}

/// A presentation with this picture on its first slide.
fn with_picture(picture: &[u8]) -> Vec<u8> {
    let shape = "<p:pic><p:nvPicPr><p:cNvPr id=\"90\" name=\"Harbour\"/><p:cNvPicPr/><p:nvPr/></p:nvPicPr>\
        <p:blipFill><a:blip r:embed=\"rId90\"/><a:srcRect r=\"25000\"/></p:blipFill><p:spPr><a:xfrm>\
        <a:off x=\"0\" y=\"0\"/><a:ext cx=\"9\" cy=\"9\"/></a:xfrm></p:spPr></p:pic></p:spTree>";
    let link = "<Relationship Id=\"rId90\" \
        Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" \
        Target=\"../media/harbour.webp\"/></Relationships>";
    let kind = "<Default Extension=\"webp\" ContentType=\"image/webp\"/></Types>";
    let change = |name: &str, text: String| match name {
        "ppt/slides/slide1.xml" => text.replace("</p:spTree>", shape),
        "ppt/slides/_rels/slide1.xml.rels" => text.replace("</Relationships>", link),
        "[Content_Types].xml" => text.replace("</Types>", kind),
        _ => text,
    };
    let more = Some(("ppt/media/harbour.webp", picture));
    rewritten(Format::Pptx, change, more)
}

#[test]
fn a_view_of_a_workbook_says_which_texts_have_two_looks() {
    let rows = "<sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>low</t></is></c>\
        <c r=\"B1\" t=\"inlineStr\"><is><r><t>high </t></r><r><rPr><b/></rPr><t>at noon</t></r></is></c>\
        </row></sheetData>";
    let change = |_: &str, text: String| text.replace("<sheetData/>", rows);
    let file = rewritten(Format::Xlsx, change, None);
    let Content::Workbook(book) = seen(Format::Xlsx, TextKind::Text, &file) else {
        panic!("not a workbook");
    };
    assert_eq!(book.cells[0].cells.len(), 2);
    assert_eq!(book.cells[0].parted, ["B1"]);
}

#[test]
fn a_view_of_a_presentation_leads_to_its_pictures() {
    use image::{ExtendedColorType, ImageEncoder as _, codecs::webp::WebPEncoder};
    let mut picture = Vec::new();
    let pixels: Vec<u8> = (0..32 * 32 * 3).map(|at| (at * 7 % 251) as u8).collect();
    WebPEncoder::new_lossless(&mut picture)
        .write_image(&pixels, 32, 32, ExtendedColorType::Rgb8)
        .unwrap();
    let file = with_picture(&picture);
    let Content::Deck(deck) = seen(Format::Pptx, TextKind::Text, &file) else {
        panic!("not a deck");
    };
    let slide = &deck.slides[0];
    let shown = slide.shapes.iter().find_map(|shape| shape.image.as_ref());
    let shown = shown.unwrap();
    assert_eq!(shown.crop, Some([0, 0, 25_000, 0]));
    let image = |file: &[u8], part: &str| view::image(Format::Pptx, part, file);
    assert_eq!(image(&file, &shown.part).unwrap(), picture);
    // Not one that ends in the middle, nothing else of the file, and none of other files.
    let half = with_picture(&picture[..picture.len() / 2]);
    assert!(matches!(image(&half, &shown.part), Err(Refusal::No(_))));
    for other in ["ppt/presentation.xml", "ppt/media/other.webp"] {
        assert!(
            matches!(image(&file, other), Err(Refusal::No(_))),
            "{other}"
        );
    }
    let word = document(&["Harbour"]);
    assert!(view::image(Format::Docx, &shown.part, &word).is_err());
}

/// Somebody else has only given it another look. That goes with it, so the person has to see
/// it first.
#[test]
fn an_old_edit_removes_nothing_that_was_changed_since() {
    let moved = |answer: Result<Vec<u8>, Refusal>| matches!(answer, Err(Refusal::Moved(_)));
    let bold = |paragraph: usize, seen: &str| WordEdit::FormatText {
        paragraph,
        seen: seen.into(),
        start: 0,
        end: seen.chars().count(),
        format: look(),
        clear: false,
    };
    let base = document(&["one", "two", "three"]);
    let table = WordEdit::InsertTable {
        paragraph: 2,
        seen: "three".into(),
        rows: 2,
        columns: 2,
    };
    let base = made(
        Format::Docx,
        &base,
        None,
        Edits::Word(vec![table, typing(3, "", 0, "cell")]),
    );
    let base = base.unwrap();
    let head = Edits::Word(vec![bold(1, "two"), bold(3, "cell")]);
    let head = made(Format::Docx, &base, None, head).unwrap();
    let edit = |step| made(Format::Docx, &base, Some(&head), Edits::Word(vec![step]));
    let paragraph = |paragraph: usize, seen: &str| {
        let seen = seen.into();
        edit(WordEdit::RemoveParagraph { paragraph, seen })
    };
    assert!(moved(paragraph(1, "two")));
    assert_eq!(paragraphs(&paragraph(0, "one").unwrap())[0], "two");
    let (table, seen) = (0, 2);
    let row = |row| edit(WordEdit::RemoveRow { table, seen, row });
    let column = |column| {
        edit(WordEdit::RemoveColumn {
            table,
            seen,
            column,
        })
    };
    assert!(moved(row(0)) && moved(column(0)));
    assert!(row(1).is_ok() && column(1).is_ok());

    let blank = blank(Format::Xlsx).unwrap();
    let start = vec![
        set("A1", CellContent::Empty, number(1.0)),
        set("A2", CellContent::Empty, number(2.0)),
    ];
    let base = made(Format::Xlsx, &blank, None, Edits::Workbook(start)).unwrap();
    let sheet = || String::from("Sheet1");
    let red = SheetEdit::FormatCells {
        sheet: sheet(),
        range: "A2".into(),
        format: CellFormat {
            fill: Some("C00000".into()),
            ..CellFormat::default()
        },
    };
    let head = made(Format::Xlsx, &base, None, Edits::Workbook(vec![red])).unwrap();
    let rows = |rows: &str| {
        let (sheet, rows) = (sheet(), rows.into());
        let edits = Edits::Workbook(vec![SheetEdit::RemoveRows { sheet, rows }]);
        made(Format::Xlsx, &base, Some(&head), edits)
    };
    assert!(moved(rows("2")) && rows("1").is_ok());
}

/// As the desktop app sends it: a line break and a letter behind it, one step after the other.
#[test]
fn letters_behind_a_new_line_break_stay_behind_it() {
    let insert = |start: usize, new: &str| TextEdit {
        start,
        end: start,
        seen: String::new(),
        new: new.into(),
    };
    let steps = vec![insert(3, "\r\n"), insert(5, "x"), insert(6, "y")];
    let done = made(Format::Text, b"one\r\ntwo\r\n", None, Edits::Text(steps)).unwrap();
    assert_eq!(done, b"one\r\nxy\r\ntwo\r\n");
}

#[test]
fn text_and_tables_keep_what_others_wrote() {
    let (base, head) = (b"one\r\ntwo\r\nthree\r\n", b"zero\r\none\r\ntwo\r\n3\r\n");
    let edit = |start: usize, seen: &str, new: &str| {
        let edits = Edits::Text(vec![TextEdit {
            start,
            end: start + seen.len(),
            seen: seen.into(),
            new: new.into(),
        }]);
        made(Format::Text, base, Some(head), edits)
    };
    let done = edit(5, "two", "zwei\nund").unwrap();
    assert_eq!(done, b"zero\r\none\r\nzwei\r\nund\r\n3\r\n");
    assert!(matches!(edit(10, "three", "drei"), Err(Refusal::Moved(_))));
    assert!(matches!(edit(5, "three", "drei"), Err(Refusal::No(_))));
    // Two in a row, the second after what the first has moved.
    let edits = vec![
        TextEdit {
            start: 0,
            end: 3,
            seen: "one".into(),
            new: "eleven".into(),
        },
        TextEdit {
            start: 8,
            end: 11,
            seen: "two".into(),
            new: "2".into(),
        },
    ];
    let done = made(Format::Text, base, Some(head), Edits::Text(edits)).unwrap();
    assert_eq!(done, b"zero\r\neleven\r\n2\r\n3\r\n");

    let (base, head) = (b"a,b\n1,2\n3,4\n", b"a,b\n0,0\n1,2\n3,4\n");
    let edits = Edits::Grid(vec![
        GridEdit::RemoveRow { row: 1 },
        GridEdit::Set {
            row: 1,
            column: 1,
            seen: "4".into(),
            value: "4,5".into(),
        },
    ]);
    let done = made(Format::Text, base, Some(head), edits).unwrap();
    assert_eq!(done, b"a,b\n0,0\n3,\"4,5\"\n");
    let Content::Grid(grid) = seen(Format::Text, TextKind::Csv, &done) else {
        panic!("not a table");
    };
    assert_eq!(grid.rows[2], ["3", "4,5"]);
    // Quotes that don't match leave it a text.
    let odd = seen(Format::Text, TextKind::Csv, b"a,\"b\n");
    assert!(matches!(odd, Content::Text(text) if text.text.concat() == "a,\"b\n"));
}

#[test]
fn a_mark_says_who_and_when_and_joins_others() {
    let base = blank(Format::Pdf).unwrap();
    let comment = |name: &str| Mark::Comment {
        page: 0,
        at: Point { x: 100.0, y: 100.0 },
        text: "Look".into(),
        color: [1.0, 0.8, 0.0],
        name: name.into(),
    };
    let corner = |x: f64, y: f64| Point { x, y };
    let highlight = Mark::Highlight {
        page: 0,
        quads: vec![Quad {
            top_left: corner(10.0, 30.0),
            top_right: corner(90.0, 30.0),
            bottom_left: corner(10.0, 10.0),
            bottom_right: corner(90.0, 10.0),
        }],
        color: [1.0, 1.0, 0.0],
        opacity: 0.5,
        note: None,
        name: "h".into(),
    };
    let head = made(Format::Pdf, &base, None, Edits::Pdf(vec![comment("a")])).unwrap();
    let done = made(Format::Pdf, &base, Some(&head), Edits::Pdf(vec![highlight])).unwrap();
    let Content::Pdf(pdf) = seen(Format::Pdf, TextKind::Text, &done) else {
        panic!("not a PDF");
    };
    let marks = &pdf.pages[0].annotations;
    let kinds: Vec<&str> = marks.iter().map(|mark| mark.kind.as_str()).collect();
    assert_eq!(kinds, ["Text", "Highlight"]);
    assert!(
        marks
            .iter()
            .all(|mark| mark.author.as_deref() == Some("Mira"))
    );
}

#[test]
fn marks_are_drawn_into_the_pages_of_a_copy_and_comments_stay() {
    let base = blank(Format::Pdf).unwrap();
    let nothing = view::drawn(&base).unwrap_err();
    assert!(matches!(nothing, Refusal::No(_)), "{nothing:?}");
    let at = |x: f64, y: f64| Point { x, y };
    let marks = vec![
        Mark::Ink {
            page: 0,
            strokes: vec![vec![at(10.0, 10.0), at(60.0, 40.0)]],
            color: [0.0, 0.2, 1.0],
            width: 2.0,
            opacity: 1.0,
            note: None,
            name: "line".into(),
        },
        Mark::Comment {
            page: 0,
            at: at(100.0, 100.0),
            text: "Look".into(),
            color: [1.0, 0.8, 0.0],
            name: "a".into(),
        },
    ];
    let marked = made(Format::Pdf, &base, None, Edits::Pdf(marks)).unwrap();
    let drawn = view::drawn(&marked).unwrap();
    let Content::Pdf(pdf) = seen(Format::Pdf, TextKind::Text, &drawn) else {
        panic!("not a PDF");
    };
    let left = pdf.pages[0].annotations.iter();
    let left: Vec<_> = left.map(|own| own.kind.as_str()).collect();
    assert_eq!(left, ["Text"]);
}

#[test]
fn a_mark_is_taken_off_again_unless_somebody_was_faster() {
    let base = blank(Format::Pdf).unwrap();
    let comment = |name: &str| Mark::Comment {
        page: 0,
        at: Point { x: 100.0, y: 100.0 },
        text: "Look".into(),
        color: [1.0, 0.8, 0.0],
        name: name.into(),
    };
    let remove = |name: &str| Mark::Remove {
        page: 0,
        name: name.into(),
        text: Some("Look".into()),
    };
    let both = Edits::Pdf(vec![comment("a"), comment("b")]);
    let both = made(Format::Pdf, &base, None, both).unwrap();
    let names = |bytes: &[u8]| {
        let Content::Pdf(pdf) = seen(Format::Pdf, TextKind::Text, bytes) else {
            panic!("not a PDF");
        };
        let marks = pdf.pages[0].annotations.iter();
        marks.filter_map(|own| own.name.clone()).collect::<Vec<_>>()
    };
    let without = Edits::Pdf(vec![remove("a")]);
    let head = made(Format::Pdf, &both, None, without.clone()).unwrap();
    assert_eq!(names(&head), ["b"]);
    // Something else went meanwhile, and that is no reason to stop.
    let done = made(
        Format::Pdf,
        &both,
        Some(&head),
        Edits::Pdf(vec![remove("b")]),
    )
    .unwrap();
    assert!(names(&done).is_empty());
    // The same one went already.
    let late = made(Format::Pdf, &both, Some(&head), without);
    assert!(matches!(late, Err(Refusal::Moved(_))), "{late:?}");
}

fn is_moved(answer: &Result<Vec<u8>, Refusal>) -> bool {
    matches!(answer, Err(Refusal::Moved(_)))
}

/// The council's table: names in the first column, and nothing in the second.
#[test]
fn an_old_edit_stays_out_of_a_paragraph_that_only_looks_the_same() {
    let steps = vec![
        WordEdit::InsertTable {
            paragraph: 0,
            seen: "t".into(),
            rows: 2,
            columns: 2,
        },
        typing(1, "", 0, "Alice"),
        typing(3, "", 0, "Bob"),
    ];
    let base = made(Format::Docx, &document(&["t"]), None, Edits::Word(steps)).unwrap();
    let after = |step| made(Format::Docx, &base, None, Edits::Word(vec![step])).unwrap();
    let mine = |head: &[u8], step| made(Format::Docx, &base, Some(head), Edits::Word(vec![step]));
    let cells = |bytes: &[u8]| -> Vec<Vec<String>> {
        let Content::Word(word) = seen(Format::Docx, TextKind::Text, bytes) else {
            panic!("not Word");
        };
        let table = word.blocks.into_iter().find_map(|block| match block {
            Block::Table(table) => Some(table),
            _ => None,
        });
        let text = |blocks: Vec<Block>| match blocks.into_iter().next() {
            Some(Block::Paragraph(paragraph)) => paragraph.text,
            _ => panic!("no text"),
        };
        let rows = table.unwrap().rows.into_iter();
        rows.map(|row| {
            row.cells
                .into_iter()
                .map(|cell| text(cell.blocks))
                .collect()
        })
        .collect()
    };
    let wider = after(WordEdit::InsertColumn {
        table: 0,
        seen: 2,
        column: 1,
    });
    assert!(is_moved(&mine(&wider, typing(2, "", 0, "5"))));
    let done = mine(&wider, typing(3, "Bob", 3, " B")).unwrap();
    assert_eq!(cells(&done), [["Alice", "", ""], ["Bob B", "", ""]]);
    // Two people fill in the same table.
    let done = mine(&after(typing(4, "", 0, "7")), typing(2, "", 0, "5")).unwrap();
    assert_eq!(cells(&done), [["Alice", "5"], ["Bob", "7"]]);

    let base = document(&["a", "same", "same", "b"]);
    let gone = WordEdit::RemoveParagraph {
        paragraph: 1,
        seen: "same".into(),
    };
    let head = made(Format::Docx, &base, None, Edits::Word(vec![gone])).unwrap();
    let step = Edits::Word(vec![typing(2, "same", 4, "!")]);
    assert!(is_moved(&made(Format::Docx, &base, Some(&head), step)));
}

#[test]
fn an_old_edit_knows_two_slides_that_look_the_same_apart() {
    let blank = blank(Format::Pptx).unwrap();
    let copy = |seen, slide| SlideEdit::DuplicateSlide { seen, slide };
    let add = |seen, at| SlideEdit::AddSlide {
        seen,
        at,
        layout: 1,
    };
    let write = |slide, new: &str| SlideEdit::Type {
        slide,
        text: 0,
        paragraph: 0,
        seen: String::new(),
        start: 0,
        end: 0,
        new: new.into(),
    };
    let base = made(Format::Pptx, &blank, None, Edits::Deck(vec![copy(1, 0)])).unwrap();
    let after = |steps| made(Format::Pptx, &base, None, Edits::Deck(steps)).unwrap();
    let mine = |head: &[u8], steps| made(Format::Pptx, &base, Some(head), Edits::Deck(steps));
    let titles = |bytes: &[u8]| -> Vec<String> {
        let Content::Deck(deck) = seen(Format::Pptx, TextKind::Text, bytes) else {
            panic!("not a deck");
        };
        let slides = deck.slides.iter();
        slides
            .map(|slide| slide.shapes[0].paragraphs[0].text.clone())
            .collect()
    };
    let head = after(vec![copy(2, 0)]);
    let done = mine(&head, vec![write(1, "Second")]).unwrap();
    assert_eq!(titles(&done), ["", "", "Second"]);
    // Both added one, and the files may give both the same number.
    let head = after(vec![add(2, 2), write(2, "Theirs")]);
    let done = mine(&head, vec![add(2, 2), write(2, "Mine")]).unwrap();
    assert_eq!(titles(&done), ["", "", "Theirs", "Mine"]);
    // Where a slide goes means something only among the slides that somebody saw.
    let shift = SlideEdit::MoveSlide {
        seen: 2,
        from: 0,
        to: 1,
    };
    assert!(is_moved(&mine(&head, vec![shift])));
}

#[test]
fn an_old_formula_is_only_written_if_it_reads_the_same_cells() {
    let costs = |cell: &str, seen, content| SheetEdit::Set {
        sheet: "Costs".into(),
        cell: cell.into(),
        seen,
        content,
        number: None,
    };
    let word = |text: &str| CellContent::Text(text.into());
    let start = vec![
        SheetEdit::AddSheet {
            name: "Costs".into(),
            at: 1,
        },
        costs("A1", CellContent::Empty, word("Rent")),
        costs("A2", CellContent::Empty, word("Food")),
        costs("B1", CellContent::Empty, number(900.0)),
        costs("B2", CellContent::Empty, number(80.0)),
    ];
    let blank = blank(Format::Xlsx).unwrap();
    let base = made(Format::Xlsx, &blank, None, Edits::Workbook(start)).unwrap();
    let mine = |theirs: SheetEdit, text: &str| {
        let head = made(Format::Xlsx, &base, None, Edits::Workbook(vec![theirs])).unwrap();
        let steps = Edits::Workbook(vec![set("A1", CellContent::Empty, formula(text))]);
        made(Format::Xlsx, &base, Some(&head), steps)
    };
    let shifted = || SheetEdit::InsertRows {
        sheet: "Costs".into(),
        rows: "1".into(),
    };
    for text in ["Costs!B2*5", "SUM(B1:B2,Costs!$B$2)", "INDIRECT(\"B2\")"] {
        assert!(is_moved(&mine(shifted(), text)), "{text}");
    }
    // This one reads nothing there.
    assert!(mine(shifted(), "B2*5").is_ok());
    // Nobody looks for what has moved: the same or not the same. That goes for each cell there.
    let other = || costs("B2", number(80.0), number(90.0));
    assert!(is_moved(&mine(other(), "Costs!B2*5")));
    assert!(is_moved(&mine(other(), "Costs!A1")));
    // Somewhere else it changes nothing.
    let elsewhere = set("D9", CellContent::Empty, number(1.0));
    let done = mine(elsewhere, "Costs!B2*5").unwrap();
    let found = cells(&done);
    assert_eq!(found[0].1, formula("Costs!B2*5"));
    assert!(mine(other(), "TODAY()+1").is_ok());
    let renamed = SheetEdit::RenameSheet {
        sheet: "Costs".into(),
        name: "Other".into(),
    };
    assert!(is_moved(&mine(renamed, "Costs!B2*5")));
}

/// What a change would put something else in place of has to be what the person saw.
#[test]
fn an_old_edit_overwrites_no_link_and_no_look_of_somebody_else() {
    let link = |paragraph: usize, seen: &str, target: &str| WordEdit::Link {
        paragraph,
        seen: seen.into(),
        start: 0,
        end: 3,
        target: target.into(),
    };
    let format = |format: TextFormat| WordEdit::FormatText {
        paragraph: 1,
        seen: "two".into(),
        start: 0,
        end: 3,
        format,
        clear: false,
    };
    let color = |color: &str| TextFormat {
        color: Some(color.into()),
        ..TextFormat::default()
    };
    let paragraph = |align: Option<Align>, style: Option<&str>| WordEdit::FormatParagraph {
        paragraph: 2,
        seen: "three".into(),
        style: style.map(Into::into),
        align,
        list: None,
        no_list: false,
    };
    let base = document(&["one", "two", "three", "four"]);
    let steps = Edits::Word(vec![link(0, "one", "https://example.org/a")]);
    let base = made(Format::Docx, &base, None, steps).unwrap();
    let theirs = vec![
        link(0, "one", "https://example.org/b"),
        format(color("C00000")),
        paragraph(Some(Align::Center), None),
    ];
    let head = made(Format::Docx, &base, None, Edits::Word(theirs)).unwrap();
    let mine = |step| made(Format::Docx, &base, Some(&head), Edits::Word(vec![step]));
    for step in [
        link(0, "one", "https://example.org/c"),
        link(0, "one", ""),
        format(color("0000C0")),
        paragraph(Some(Align::Right), None),
        WordEdit::JoinParagraphs {
            paragraph: 1,
            seen: "two".into(),
        },
    ] {
        assert!(is_moved(&mine(step.clone())), "{step:?}");
    }
    // Something else about the same words, and the same about others.
    let bold = TextFormat {
        bold: Some(true),
        ..TextFormat::default()
    };
    for step in [
        format(bold),
        paragraph(None, Some("Heading1")),
        link(3, "four", "https://example.org/c"),
    ] {
        assert!(mine(step.clone()).is_ok(), "{step:?}");
    }
}

#[test]
fn an_old_edit_overwrites_no_shape_of_somebody_else() {
    let base = blank(Format::Pptx).unwrap();
    let Content::Deck(deck) = seen(Format::Pptx, TextKind::Text, &base) else {
        panic!("not a deck");
    };
    let (shape, was) = (
        deck.slides[0].shapes[0].id,
        deck.slides[0].shapes[0].geometry,
    );
    let place = |x: i64| SlideEdit::PlaceShape {
        slide: 0,
        shape,
        seen: was,
        geometry: Geometry {
            x,
            y: 0,
            width: 900_000,
            height: 900_000,
            rotation: 0,
            flip_horizontal: false,
            flip_vertical: false,
        },
    };
    let style = |color: Option<&str>, width: Option<u32>| SlideEdit::StyleShape {
        slide: 0,
        shape,
        fill: color.map(|color| Paint::Solid {
            color: color.into(),
        }),
        line: width.map(|width| Line {
            paint: None,
            width: Some(width),
        }),
    };
    let theirs = Edits::Deck(vec![place(1000), style(Some("C00000"), None)]);
    let head = made(Format::Pptx, &base, None, theirs).unwrap();
    let mine = |step| made(Format::Pptx, &base, Some(&head), Edits::Deck(vec![step]));
    assert!(is_moved(&mine(place(2000))));
    assert!(is_moved(&mine(style(Some("0000C0"), None))));
    assert!(mine(style(None, Some(12_700))).is_ok());
}

#[test]
fn an_old_edit_overwrites_no_look_of_somebody_else_in_a_sheet() {
    let sheet = || String::from("Sheet1");
    let format = |format: CellFormat| SheetEdit::FormatCells {
        sheet: sheet(),
        range: "A1:B2".into(),
        format,
    };
    let fill = |color: &str| {
        format(CellFormat {
            fill: Some(color.into()),
            ..CellFormat::default()
        })
    };
    let width = |columns: &str, width: f64| SheetEdit::SetColumnWidth {
        sheet: sheet(),
        columns: columns.into(),
        width: Some(width),
    };
    let height = |rows: &str, height: f64| SheetEdit::SetRowHeight {
        sheet: sheet(),
        rows: rows.into(),
        height: Some(height),
    };
    let merge = |range: &str| SheetEdit::MergeCells {
        sheet: sheet(),
        range: range.into(),
    };
    let blank = blank(Format::Xlsx).unwrap();
    let start = Edits::Workbook(vec![set("A1", CellContent::Empty, number(1.0))]);
    let base = made(Format::Xlsx, &blank, None, start).unwrap();
    let theirs = vec![
        fill("C00000"),
        width("B", 20.0),
        height("3", 30.0),
        merge("C5:D5"),
    ];
    let head = made(Format::Xlsx, &base, None, Edits::Workbook(theirs)).unwrap();
    let mine = |step| {
        made(
            Format::Xlsx,
            &base,
            Some(&head),
            Edits::Workbook(vec![step]),
        )
    };
    for step in [
        fill("0000C0"),
        width("A:C", 9.0),
        height("2:3", 9.0),
        merge("C5:C6"),
    ] {
        assert!(is_moved(&mine(step.clone())), "{step:?}");
    }
    let bold = CellFormat {
        bold: Some(true),
        ..CellFormat::default()
    };
    for step in [
        format(bold),
        width("C", 9.0),
        height("4", 9.0),
        merge("C6:D6"),
    ] {
        assert!(mine(step.clone()).is_ok(), "{step:?}");
    }
}

#[test]
fn an_old_change_of_sheets_or_rows_needs_them_where_they_were() {
    let new = |name: &str, at| SheetEdit::AddSheet {
        name: name.into(),
        at,
    };
    let rename = |sheet: &str, name: &str| SheetEdit::RenameSheet {
        sheet: sheet.into(),
        name: name.into(),
    };
    let turn = || SheetEdit::MoveSheet {
        sheet: "Two".into(),
        to: 0,
    };
    let rows = |sheet: &str| SheetEdit::InsertRows {
        sheet: sheet.into(),
        rows: "1".into(),
    };
    let columns = |sheet: &str| SheetEdit::InsertColumns {
        sheet: sheet.into(),
        columns: "A".into(),
    };
    let blank = blank(Format::Xlsx).unwrap();
    let start = vec![new("Two", 1), set("A1", CellContent::Empty, number(1.0))];
    let base = made(Format::Xlsx, &blank, None, Edits::Workbook(start)).unwrap();
    let mine = |theirs: Vec<SheetEdit>, step: SheetEdit| {
        let head = made(Format::Xlsx, &base, None, Edits::Workbook(theirs)).unwrap();
        made(
            Format::Xlsx,
            &base,
            Some(&head),
            Edits::Workbook(vec![step]),
        )
    };
    for step in [new("Mine", 1), turn()] {
        assert!(
            is_moved(&mine(vec![new("Theirs", 2)], step.clone())),
            "{step:?}"
        );
        assert!(mine(vec![rows("Two")], step.clone()).is_ok(), "{step:?}");
    }
    for step in [rows("Sheet1"), columns("Sheet1")] {
        assert!(
            is_moved(&mine(vec![rows("Sheet1")], step.clone())),
            "{step:?}"
        );
        assert!(mine(vec![rows("Two")], step.clone()).is_ok(), "{step:?}");
    }
    // Another sheet has got its name, and holds as little.
    let taken = vec![rename("Two", "Old"), new("Two", 2)];
    assert!(is_moved(&mine(taken.clone(), rename("Two", "Mine"))));
    assert!(is_moved(&mine(taken, rows("Two"))));
}

#[test]
fn an_old_look_of_a_text_on_a_slide_overwrites_none_of_somebody_else() {
    let blank = blank(Format::Pptx).unwrap();
    let seen = || String::from("one");
    let steps = vec![
        SlideEdit::Type {
            slide: 0,
            text: 0,
            paragraph: 0,
            seen: String::new(),
            start: 0,
            end: 0,
            new: "one".into(),
        },
        SlideEdit::SplitParagraph {
            slide: 0,
            text: 0,
            paragraph: 0,
            seen: seen(),
            at: 3,
        },
    ];
    let base = made(Format::Pptx, &blank, None, Edits::Deck(steps)).unwrap();
    let format = |format: TextFormat| SlideEdit::FormatText {
        slide: 0,
        text: 0,
        paragraph: 0,
        seen: seen(),
        start: 0,
        end: 3,
        format,
        clear: false,
    };
    let color = |color: &str| {
        format(TextFormat {
            color: Some(color.into()),
            ..TextFormat::default()
        })
    };
    let paragraph = |paragraph, seen: &str, align, level| SlideEdit::FormatParagraph {
        slide: 0,
        text: 0,
        paragraph,
        seen: seen.into(),
        align,
        level,
        list: None,
        no_list: false,
    };
    let join = || SlideEdit::JoinParagraphs {
        slide: 0,
        text: 0,
        paragraph: 0,
        seen: seen(),
    };
    let mine = |theirs: SlideEdit, step: SlideEdit| {
        let head = made(Format::Pptx, &base, None, Edits::Deck(vec![theirs])).unwrap();
        made(Format::Pptx, &base, Some(&head), Edits::Deck(vec![step]))
    };
    let center = || paragraph(0, "one", Some(Align::Center), None);
    assert!(is_moved(&mine(color("C00000"), color("0000C0"))));
    assert!(mine(center(), color("0000C0")).is_ok());
    assert!(is_moved(&mine(
        center(),
        paragraph(0, "one", Some(Align::Right), None)
    )));
    assert!(mine(center(), paragraph(0, "one", None, Some(1))).is_ok());
    let second = paragraph(1, "", Some(Align::Center), None);
    assert!(is_moved(&mine(second, join())) && mine(center(), join()).is_ok());
}

/// A part of a picture means nothing in another one, and neither does a turn.
#[test]
fn an_old_change_of_a_picture_is_never_made_to_another() {
    use image::{ExtendedColorType, ImageEncoder as _, codecs::webp::WebPEncoder};
    let picture = |light: u8| {
        let mut made = Vec::new();
        let encoder = WebPEncoder::new_lossless(&mut made);
        let pixels = [light; 12];
        encoder
            .write_image(&pixels, 2, 2, ExtendedColorType::Rgb8)
            .unwrap();
        made
    };
    let turn = || Edits::Picture(vec![aulora_api::documents::PictureEdit::RotateRight]);
    let (base, head) = (picture(1), picture(9));
    assert!(made(Format::Webp, &base, None, turn()).is_ok());
    assert!(is_moved(&made(Format::Webp, &base, Some(&head), turn())));
}

#[test]
fn an_old_change_of_columns_fits_only_the_same_rows() {
    let base = b"Name,Amount\na,1\nb,2\n";
    let edit = |head: &[u8], step| made(Format::Text, base, Some(head), Edits::Grid(vec![step]));
    let row = || GridEdit::InsertRow {
        row: 3,
        values: vec!["c".into(), "4".into()],
    };
    let head = b"Name,Amount\na,1\nnew,3\nb,2\n";
    assert!(is_moved(&edit(head, GridEdit::InsertColumn { column: 1 })));
    assert!(is_moved(&edit(head, GridEdit::RemoveColumn { column: 0 })));
    let done = edit(head, row()).unwrap();
    assert_eq!(done, b"Name,Amount\na,1\nnew,3\nb,2\nc,4\n");
    // The second value isn't an amount any more.
    let head = b"Name,Kind,Amount\na,x,1\nb,x,2\n";
    assert!(is_moved(&edit(head, row())));
    // The file is read with the same character from one step to the next, and afterwards.
    let put = |column, seen: &str, value: &str| GridEdit::Set {
        row: 0,
        column,
        seen: seen.into(),
        value: value.into(),
    };
    let steps = Edits::Grid(vec![put(0, "A", "x;y;z"), put(1, "B", "C")]);
    let done = made(Format::Text, b"A,B", None, steps).unwrap();
    assert_eq!(done, b"\"x;y;z\",C");
    let Content::Grid(grid) = seen(Format::Text, TextKind::Csv, &done) else {
        panic!("not a table");
    };
    assert_eq!(grid.rows, [["x;y;z", "C"]]);
    // One of three lines that are the same.
    let typed = Edits::Text(vec![TextEdit {
        start: 2,
        end: 3,
        seen: "x".into(),
        new: "y".into(),
    }]);
    let head = b"x\nx\nx\nend\n";
    assert!(is_moved(&made(
        Format::Text,
        b"x\nx\nend\n",
        Some(head),
        typed
    )));
}

/// A PDF of one page with this line. Whatever it says, its objects and its size are the same.
fn printed(words: &str) -> Vec<u8> {
    let content = format!("BT /F 14 Tf 50 700 Td ({words}) Tj ET");
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R \
         /Resources << /Font << /F 5 0 R >> >> >>"
            .to_owned(),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
    ];
    numbered(&objects)
}

/// A PDF of these objects, from number 1 on. The first is the catalog.
fn numbered(objects: &[String]) -> Vec<u8> {
    let mut made = String::from("%PDF-1.7\n");
    let mut entries = String::from("0000000000 65535 f \n");
    for (number, object) in (1..).zip(objects) {
        entries += &format!("{:010} 00000 n \n", made.len());
        made += &format!("{number} 0 obj\n{object}\nendobj\n");
    }
    let (start, size) = (made.len(), objects.len() + 1);
    made += &format!(
        "xref\n0 {size}\n{entries}trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n"
    );
    made.into_bytes()
}

#[test]
fn an_old_mark_goes_only_onto_the_page_that_it_was_made_for() {
    let mark = |name: &str| {
        let edit = Mark::Comment {
            page: 0,
            at: Point { x: 100.0, y: 700.0 },
            text: "Too much".into(),
            color: [1.0, 0.8, 0.0],
            name: name.into(),
        };
        Edits::Pdf(vec![edit])
    };
    let base = printed("Pay 10 on Monday");
    let marked = made(Format::Pdf, &base, None, mark("theirs")).unwrap();
    assert!(made(Format::Pdf, &base, Some(&marked), mark("mine")).is_ok());
    let revised = printed("Pay 99 on Sunday");
    assert_eq!(revised.len(), base.len());
    assert!(is_moved(&made(
        Format::Pdf,
        &base,
        Some(&revised),
        mark("mine")
    )));
}

/// A PDF of one page with a field that holds `value` and shows `shown`. The page itself is the same
/// each time.
fn filled_in(value: &str, shown: &str) -> Vec<u8> {
    let stream = |entries: &str, content: &str| {
        let size = content.len();
        format!("<< {entries} /Length {size} >>\nstream\n{content}\nendstream")
    };
    numbered(&[
        "<< /Type /Catalog /Pages 2 0 R /AcroForm << /Fields [6 0 R] >> >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Contents 4 0 R \
         /Resources << /Font << /F 5 0 R >> >> /Annots [6 0 R] >>"
            .to_owned(),
        stream("", "BT /F 14 Tf 50 700 Td (Amount) Tj ET"),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_owned(),
        format!(
            "<< /Type /Annot /Subtype /Widget /FT /Tx /T (amount) /V ({value}) /F 4 /P 3 0 R \
             /Rect [120 695 200 715] /AP << /N 7 0 R >> >>"
        ),
        stream(
            "/Type /XObject /Subtype /Form /BBox [0 0 80 20] /Resources << /Font << /F 5 0 R >> >>",
            &format!("BT /F 14 Tf 2 5 Td ({shown}) Tj ET"),
        ),
    ])
}

/// The council's: an amount in a form was changed after somebody had marked the old one.
#[test]
fn an_old_mark_stays_off_a_field_that_was_filled_in_anew() {
    let corner = |x: f64, y: f64| Point { x, y };
    let highlight = Mark::Highlight {
        page: 0,
        quads: vec![Quad {
            top_left: corner(120.0, 715.0),
            top_right: corner(200.0, 715.0),
            bottom_left: corner(120.0, 695.0),
            bottom_right: corner(200.0, 695.0),
        }],
        color: [1.0, 1.0, 0.0],
        opacity: 0.5,
        note: None,
        name: "mine".into(),
    };
    let ink = Mark::Ink {
        page: 0,
        strokes: vec![vec![corner(120.0, 690.0), corner(200.0, 690.0)]],
        width: 2.0,
        color: [1.0, 0.0, 0.0],
        opacity: 1.0,
        note: None,
        name: "mine".into(),
    };
    let comment = |name: &str| Mark::Comment {
        page: 0,
        at: corner(210.0, 705.0),
        text: "Too much".into(),
        color: [1.0, 0.8, 0.0],
        name: name.into(),
    };
    let put = |base: &[u8], head: Option<&[u8]>, mark: &Mark| {
        made(Format::Pdf, base, head, Edits::Pdf(vec![mark.clone()]))
    };
    let base = filled_in("10", "10");
    let marked = put(&base, None, &comment("theirs")).unwrap();
    let paid = [
        filled_in("99", "99"),
        filled_in("99", "10"),
        filled_in("10", "99"),
    ];
    for mine in [&highlight, &ink, &comment("mine")] {
        // Somebody else has only marked it, too.
        let done = put(&base, Some(&marked), mine).unwrap();
        let Content::Pdf(pdf) = seen(Format::Pdf, TextKind::Text, &done) else {
            panic!("not a PDF");
        };
        assert_eq!(pdf.pages[0].annotations.len(), 3, "{mine:?}");
        for head in &paid {
            assert!(is_moved(&put(&base, Some(head), mine)), "{mine:?}");
        }
    }
    // A mark that is taken off is known by its name, whatever is under it.
    let remove = Mark::Remove {
        page: 0,
        name: "theirs".into(),
        text: Some("Too much".into()),
    };
    let head = put(&paid[0], None, &comment("theirs")).unwrap();
    assert!(put(&marked, Some(&head), &remove).is_ok());
}

fn costs(cell: &str, seen: CellContent, content: CellContent) -> SheetEdit {
    SheetEdit::Set {
        sheet: "Costs".into(),
        cell: cell.into(),
        seen,
        content,
        number: None,
    }
}

/// `Sheet1`, and `Costs` with these.
fn with_costs(held: Vec<(&str, CellContent)>) -> Vec<u8> {
    let mut steps = vec![SheetEdit::AddSheet {
        name: "Costs".into(),
        at: 1,
    }];
    let held = held.into_iter();
    steps.extend(held.map(|(cell, content)| costs(cell, CellContent::Empty, content)));
    let blank = blank(Format::Xlsx).unwrap();
    made(Format::Xlsx, &blank, None, Edits::Workbook(steps)).unwrap()
}

fn rows_in_costs(rows: &str) -> SheetEdit {
    SheetEdit::InsertRows {
        sheet: "Costs".into(),
        rows: rows.into(),
    }
}

/// All formulas look the same to whoever looks for the rows, and one more came in front of them.
#[test]
fn an_old_formula_stays_out_of_rows_that_look_alike() {
    let base = with_costs(vec![("A1", formula("10*1")), ("A2", formula("20*1"))]);
    let theirs = vec![
        rows_in_costs("1"),
        costs("A1", CellContent::Empty, formula("5*1")),
        costs("B1", CellContent::Empty, CellContent::Text("new".into())),
    ];
    let head = made(Format::Xlsx, &base, None, Edits::Workbook(theirs)).unwrap();
    let mine = set("A1", CellContent::Empty, formula("Costs!A2"));
    let mine = Edits::Workbook(vec![mine]);
    assert!(is_moved(&made(Format::Xlsx, &base, Some(&head), mine)));
}

/// The council's: the row in front looks like the old last one, which has got a note.
#[test]
fn an_old_formula_does_not_take_the_formula_in_front_for_its_own() {
    let word = |text: &str| CellContent::Text(text.into());
    let columns = SheetEdit::InsertColumns {
        sheet: "Costs".into(),
        columns: "B".into(),
    };
    for (heads, amount, inserted, note) in [
        (["B1", "C1"], "A2", rows_in_costs("2"), "B3"),
        (["A2", "A3"], "B1", columns, "C2"),
    ] {
        let base = with_costs(vec![
            ("A1", word("Costs")),
            (heads[0], word("Notes")),
            (heads[1], word("Sentinel")),
            (amount, formula("10*1")),
        ]);
        let theirs = vec![
            inserted,
            costs(amount, CellContent::Empty, formula("5*1")),
            costs(note, CellContent::Empty, word("Original purchase")),
        ];
        let head = made(Format::Xlsx, &base, None, Edits::Workbook(theirs)).unwrap();
        let reads = formula(&format!("Costs!{amount}"));
        let mine = Edits::Workbook(vec![set("A1", CellContent::Empty, reads)]);
        let stale = made(Format::Xlsx, &base, Some(&head), mine.clone());
        assert!(is_moved(&stale), "{amount}: {stale:?}");
        // Her version with something of his: her formula stays there.
        let own = made(Format::Xlsx, &base, None, mine).unwrap();
        let taken = Edits::Workbook(vec![costs(note, CellContent::Empty, word("Purchase"))]);
        let both = change::mixed(Format::Xlsx, &own, &head, &taken);
        assert!(matches!(both, Err(Refusal::Moved(_))), "{amount}: {both:?}");
    }
    // A formula that was filled down reads the same in the row that came in front.
    let base = with_costs(vec![
        ("A1", word("Sum")),
        ("C1", word("Note")),
        ("B2", formula("A2*2")),
    ]);
    let theirs = vec![
        rows_in_costs("2"),
        costs("B2", CellContent::Empty, formula("A2*2")),
        costs("C3", CellContent::Empty, word("Original")),
    ];
    let head = made(Format::Xlsx, &base, None, Edits::Workbook(theirs)).unwrap();
    let mine = || Edits::Workbook(vec![set("A1", CellContent::Empty, formula("Costs!B2"))]);
    assert!(is_moved(&made(Format::Xlsx, &base, Some(&head), mine())));
    // With a word beside it, the last row is known, and a value can still go there.
    let base = with_costs(vec![("A1", word("Sum")), ("B1", formula("2*2"))]);
    let theirs = Edits::Workbook(vec![costs("A2", CellContent::Empty, word("More"))]);
    let head = made(Format::Xlsx, &base, None, theirs).unwrap();
    let mine = Edits::Workbook(vec![costs("C1", CellContent::Empty, number(1.0))]);
    made(Format::Xlsx, &base, Some(&head), mine).unwrap();
}

/// The council's: a new first purchase came and the last one went, so as many rows hold a formula as
/// before, and each of them is another one.
#[test]
fn nothing_old_goes_into_rows_that_moved_while_as_many_are_left() {
    let word = |text: &str| CellContent::Text(text.into());
    let columns = |columns: &str, comes: bool| {
        let (sheet, columns) = (String::from("Costs"), columns.into());
        match comes {
            true => SheetEdit::InsertColumns { sheet, columns },
            false => SheetEdit::RemoveColumns { sheet, columns },
        }
    };
    let last_row = SheetEdit::RemoveRows {
        sheet: "Costs".into(),
        rows: "5".into(),
    };
    for (places, beside, [comes, goes]) in [
        (["A2", "A3", "A4"], "B2", [rows_in_costs("2"), last_row]),
        (
            ["B1", "C1", "D1"],
            "B2",
            [columns("B", true), columns("E", false)],
        ),
    ] {
        let mut held = vec![("A1", word("Costs"))];
        let amounts = ["10*1", "20*1", "30*1"].map(formula);
        held.extend(places.into_iter().zip(amounts));
        let base = with_costs(held);
        let first = costs(places[0], CellContent::Empty, formula("5*1"));
        // The second time one of those that moved has got a note.
        let note = match places[1] {
            "A3" => "B3",
            _ => "C2",
        };
        let note = costs(note, CellContent::Empty, word("Original"));
        let moves = vec![comes, first, goes];
        let noted = [moves.clone(), vec![note]].concat();
        for theirs in [moves, noted] {
            let head = made(Format::Xlsx, &base, None, Edits::Workbook(theirs)).unwrap();
            let mine = |step| {
                let steps = Edits::Workbook(vec![step]);
                made(Format::Xlsx, &base, Some(&head), steps)
            };
            let reads = formula(&format!("Costs!{}", places[0]));
            assert!(is_moved(&mine(set("A1", CellContent::Empty, reads))));
            let value = costs(beside, CellContent::Empty, number(1.0));
            assert!(is_moved(&mine(value)), "{places:?}");
        }
    }
}

/// `Sheet1` with two prices and a sum of what a name stands for.
fn with_names(second: f64, price: &str, rate: &str) -> Vec<u8> {
    let rows = format!(
        "<sheetData><row r=\"1\"><c r=\"C1\"><f>Price*Rate</f></c></row>\
         <row r=\"2\"><c r=\"A2\" t=\"inlineStr\"><is><t>Old</t></is></c>\
         <c r=\"B2\"><v>10</v></c></row>\
         <row r=\"3\"><c r=\"A3\" t=\"inlineStr\"><is><t>New</t></is></c>\
         <c r=\"B3\"><v>{second}</v></c></row></sheetData>"
    );
    let names = format!(
        "</sheets><definedNames><definedName name=\"Price\">{price}</definedName>\
         <definedName name=\"Rate\">{rate}</definedName></definedNames>"
    );
    let change = |name: &str, text: String| match name {
        "xl/workbook.xml" => text.replace("</sheets>", &names),
        _ => text.replace("<sheetData/>", &rows),
    };
    rewritten(Format::Xlsx, change, None)
}

/// A formula can say the same in both versions and mean something else.
#[test]
fn a_name_that_stands_for_something_else_is_no_name_for_the_same() {
    let old = "Sheet1!$B$2";
    let alice = with_names(30.0, old, "2");
    let taken = || Edits::Workbook(vec![set("B3", number(25.0), number(30.0))]);
    let solve = |bob: &[u8]| change::mixed(Format::Xlsx, bob, &alice, &taken());
    solve(&with_names(25.0, old, "2")).unwrap();
    // Another price, and another number under a name that is no place at all.
    for bob in [
        with_names(25.0, "Sheet1!$B$3", "2"),
        with_names(25.0, old, "3"),
    ] {
        match solve(&bob) {
            Err(Refusal::Moved(why)) => assert!(why.contains("C1"), "{why}"),
            other => panic!("{other:?}"),
        }
        // The same for a formula that was written before the name changed.
        let mine = Edits::Workbook(vec![set("D1", CellContent::Empty, formula("Rate*2"))]);
        let base = with_names(25.0, old, "2");
        assert!(is_moved(&made(Format::Xlsx, &base, Some(&bob), mine)));
    }
    // What it reads can itself read what somebody has changed.
    let base = with_costs(vec![("A1", formula("Sheet1!B9")), ("B1", number(1.0))]);
    let theirs = Edits::Workbook(vec![set("B9", CellContent::Empty, number(7.0))]);
    let head = made(Format::Xlsx, &base, None, theirs).unwrap();
    let third = SheetEdit::AddSheet {
        name: "Third".into(),
        at: 2,
    };
    let written = SheetEdit::Set {
        sheet: "Third".into(),
        cell: "A1".into(),
        seen: CellContent::Empty,
        content: formula("Costs!A1"),
        number: None,
    };
    let mine = Edits::Workbook(vec![third, written]);
    assert!(is_moved(&made(Format::Xlsx, &base, Some(&head), mine)));
}

/// `Sheet1` with the table `Costs` of three amounts, and their sum beside it. `says` is what the
/// table says of itself.
fn with_table(first: f64, says: &str) -> Vec<u8> {
    let word =
        |at: &str, text: &str| format!("<c r=\"{at}\" t=\"inlineStr\"><is><t>{text}</t></is></c>");
    let amount = |row: u32, item: &str, amount: f64| {
        let item = word(&format!("A{row}"), item);
        format!("<row r=\"{row}\">{item}<c r=\"B{row}\"><v>{amount}</v></c></row>")
    };
    let rows = [
        format!(
            "<sheetData><row r=\"1\">{}{}<c r=\"D1\"><f>SUM(Costs[Cost])</f></c>{}</row>",
            word("A1", "Item"),
            word("B1", "Cost"),
            word("E1", "in all")
        ),
        amount(2, "Rent", first),
        amount(3, "Food", 20.0),
        amount(4, "Books", 30.0),
        "</sheetData><tableParts count=\"1\"><tablePart \
         xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" r:id=\"rId1\"/></tableParts>"
            .to_owned(),
    ]
    .concat();
    let kind = "<Override PartName=\"/xl/tables/table1.xml\" ContentType=\"application/\
        vnd.openxmlformats-officedocument.spreadsheetml.table+xml\"/></Types>";
    let change = |name: &str, text: String| match name {
        "[Content_Types].xml" => text.replace("</Types>", kind),
        _ => text.replace("<sheetData/>", &rows),
    };
    let links = "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
        <Relationship Id=\"rId1\" Target=\"../tables/table1.xml\" \
        Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/table\"/>\
        </Relationships>";
    let table = format!(
        "<table xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" id=\"1\" \
         name=\"Costs\" displayName=\"Costs\" {says}><tableColumns count=\"2\">\
         <tableColumn id=\"1\" name=\"Item\"/><tableColumn id=\"2\" name=\"Cost\"/></tableColumns></table>"
    );
    let links = Some(("xl/worksheets/_rels/sheet1.xml.rels", links.as_bytes()));
    let linked = rewritten(Format::Xlsx, change, links);
    let table = Some(("xl/tables/table1.xml", table.as_bytes()));
    altered(linked, |_, text| text, table)
}

/// The council's: the last of three amounts is the total now. No cell holds anything else, and the
/// sum is another one.
#[test]
fn a_formula_depends_on_the_rows_that_a_table_counts() {
    let whole = "ref=\"A1:B4\"";
    let base = with_table(10.0, whole);
    let sum = |file: &[u8]| {
        let found = cells(file).into_iter().find(|cell| cell.0 == "D1").unwrap();
        match found.2 {
            Some(CellResult::Known { value, .. }) => value,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(sum(&base), number(60.0));
    let double = || set("E2", CellContent::Empty, formula("D1*2"));
    let stale =
        |head: &[u8], step| made(Format::Xlsx, &base, Some(head), Edits::Workbook(vec![step]));
    let solve = |side: &[u8], other: &[u8], step| {
        change::mixed(Format::Xlsx, side, other, &Edits::Workbook(vec![step]))
    };
    let refused = |answer: Result<(), Refusal>, cell: &str| match answer {
        Err(Refusal::Moved(why)) => assert!(why.contains(cell), "{why}"),
        other => panic!("{other:?}"),
    };
    let dearer = || set("B2", number(10.0), number(12.0));
    let other = with_table(12.0, whole);
    let mine = made(Format::Xlsx, &base, None, Edits::Workbook(vec![double()])).unwrap();
    assert!(stale(&base, double()).is_ok());
    assert!(stale(&other, set("E2", CellContent::Empty, number(1.0))).is_ok());
    solve(&base, &other, dearer()).unwrap();
    solve(&base, &mine, double()).unwrap();
    for (says, now) in [
        ("ref=\"A1:B4\" totalsRowCount=\"1\"", 30.0),
        ("ref=\"A1:B4\" headerRowCount=\"0\"", 60.0),
        ("ref=\"A1:B3\"", 30.0),
    ] {
        let head = with_table(10.0, says);
        assert_eq!(sum(&head), number(now), "{says}");
        // `D1` says the same as before, and gives something else.
        assert!(is_moved(&stale(&head, double())), "{says}");
        // A value doesn't care.
        let value = set("E2", CellContent::Empty, number(1.0));
        assert!(stale(&head, value).is_ok(), "{says}");
        // One version made of both: a formula that stays, and one that comes along.
        refused(solve(&head, &other, dearer()), "D1");
        refused(solve(&head, &mine, double()), "E2");
    }
}

/// A day is a number that counts from 1900 or from 1904, as the file says.
#[test]
fn an_old_number_stays_out_of_a_file_that_counts_its_days_from_another_year() {
    let from = |year: &str| {
        let kind = "<c r=\"A1\" t=\"inlineStr\"><is><t>Day</t></is></c>";
        let rows = format!("<sheetData><row r=\"1\">{kind}</row></sheetData>");
        let change = |name: &str, text: String| match name {
            "xl/workbook.xml" => text.replacen("<sheets>", &format!("{year}<sheets>"), 1),
            _ => text.replace("<sheetData/>", &rows),
        };
        rewritten(Format::Xlsx, change, None)
    };
    let (base, head) = (from("<workbookPr date1904=\"1\"/>"), from(""));
    let first = |file: &[u8]| match seen(Format::Xlsx, TextKind::Text, file) {
        Content::Workbook(book) => book.from_1904,
        other => panic!("{other:?}"),
    };
    assert_eq!((first(&base), first(&head)), (true, false));
    let mine = |head: Option<&[u8]>, content| {
        let steps = vec![set("A2", CellContent::Empty, content)];
        made(Format::Xlsx, &base, head, Edits::Workbook(steps))
    };
    assert!(is_moved(&mine(Some(&head), number(44_922.0))));
    // Words mean the same in both, and so does a number in a file that counts as before.
    let word = CellContent::Text("later".into());
    assert!(mine(Some(&head), word.clone()).is_ok());
    let other = mine(None, word).unwrap();
    let steps = vec![set("B1", CellContent::Empty, number(44_922.0))];
    made(Format::Xlsx, &base, Some(&other), Edits::Workbook(steps)).unwrap();
}

/// Another program can give one word of a cell a look of its own. A new text drops that.
#[test]
fn an_old_text_does_not_take_the_look_of_a_word_away() {
    let with = |bold: &str, slanted: &str| {
        let words = format!(
            "<r><rPr>{bold}</rPr><t xml:space=\"preserve\">high </t></r>\
             <r><rPr>{slanted}</rPr><t>tide</t></r>"
        );
        let words = words.replace("<rPr></rPr>", "");
        let rows = format!(
            "<sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is>{words}</is></c>\
             <c r=\"B1\" t=\"inlineStr\"><is><t>June</t></is></c></row></sheetData>"
        );
        let change = |_: &str, text: String| text.replace("<sheetData/>", &rows);
        rewritten(Format::Xlsx, change, None)
    };
    let word = |text: &str| CellContent::Text(text.into());
    let (plain, bold) = (with("", ""), with("<b/>", ""));
    let mine = |base: &[u8], head: &[u8], cell: &str, was: &str| {
        let steps = Edits::Workbook(vec![set(cell, word(was), word("low"))]);
        made(Format::Xlsx, base, Some(head), steps)
    };
    assert!(is_moved(&mine(&plain, &bold, "A1", "high tide")));
    // Both versions have a word with a look, but not the same, or all of the text has it.
    assert!(is_moved(&mine(
        &bold,
        &with("<b/>", "<i/>"),
        "A1",
        "high tide"
    )));
    assert!(is_moved(&mine(
        &plain,
        &with("<b/>", "<b/>"),
        "A1",
        "high tide"
    )));
    // The words and the looks are the same, and only where the bold ones end isn't.
    let ends = |bold: &str, plain: &str| {
        let words = format!("<r><rPr><b/></rPr><t>{bold}</t></r><r><t>{plain}</t></r>");
        let rows = format!(
            "<sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is>{words}</is></c></row></sheetData>"
        );
        let change = |_: &str, text: String| text.replace("<sheetData/>", &rows);
        rewritten(Format::Xlsx, change, None)
    };
    for (was, is) in [(("AB", "CD"), ("ABC", "D")), (("ABCD", ""), ("AB", "CD"))] {
        let (was, is) = (ends(was.0, was.1), ends(is.0, is.1));
        assert!(is_moved(&mine(&was, &is, "A1", "ABCD")));
        assert!(mine(&was, &was, "A1", "ABCD").is_ok());
    }
    // It is nothing new for whoever saw it, and another cell has nothing to do with it.
    assert!(mine(&bold, &bold, "A1", "high tide").is_ok());
    assert!(mine(&plain, &bold, "B1", "June").is_ok());
}

/// The name stands for another cell, and only that cell reads the price that is taken over.
#[test]
fn a_name_is_followed_through_the_cells_that_it_stands_for() {
    let calc = |cell: &str, text: &str| SheetEdit::Set {
        sheet: "Calc".into(),
        cell: cell.into(),
        seen: CellContent::Empty,
        content: formula(text),
        number: None,
    };
    let start = with_costs(vec![("B2", number(10.0)), ("B3", number(20.0))]);
    let steps = vec![
        SheetEdit::AddSheet {
            name: "Calc".into(),
            at: 2,
        },
        calc("A1", "Costs!B2"),
        calc("A2", "Costs!B3"),
    ];
    let start = made(Format::Xlsx, &start, None, Edits::Workbook(steps)).unwrap();
    let version = |price: &str, second: f64| {
        let names = format!(
            "</sheets><definedNames><definedName name=\"Price\">{price}</definedName></definedNames>"
        );
        let change = |name: &str, text: String| match name {
            "xl/workbook.xml" => text.replace("</sheets>", &names),
            _ => text,
        };
        let steps = vec![
            costs("B3", number(20.0), number(second)),
            set("A1", CellContent::Empty, formula("Price")),
        ];
        let named = altered(start.clone(), change, None);
        made(Format::Xlsx, &named, None, Edits::Workbook(steps)).unwrap()
    };
    let alice = version("Calc!$A$1", 30.0);
    let taken = Edits::Workbook(vec![costs("B3", number(25.0), number(30.0))]);
    let solve = |bob: &[u8]| change::mixed(Format::Xlsx, bob, &alice, &taken);
    solve(&version("Calc!$A$1", 25.0)).unwrap();
    match solve(&version("Calc!$A$2", 25.0)) {
        Err(Refusal::Moved(why)) => assert!(why.contains("Sheet1") && why.contains("A1"), "{why}"),
        other => panic!("{other:?}"),
    }
}

/// The contents are the same, and the same formula gives something else.
#[test]
fn a_formula_also_depends_on_what_no_cell_holds() {
    let file = |first: f64, third: &str, after: &str, calculates: &str| {
        let rows = format!(
            "<sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>Costs</t></is></c>\
             <c r=\"C1\"><f>SUBTOTAL(109,B2:B3)</f></c></row>\
             <row r=\"2\"><c r=\"B2\"><v>{first}</v></c></row>\
             <row r=\"3\"{third}><c r=\"B3\"><v>30</v></c></row></sheetData>{after}"
        );
        let ends = format!("</sheets>{calculates}");
        let change = |name: &str, text: String| match name {
            "xl/workbook.xml" => text.replace("</sheets>", &ends),
            _ => text.replace("<sheetData/>", &rows),
        };
        rewritten(Format::Xlsx, change, None)
    };
    let filter = "<autoFilter ref=\"A1:B3\"/>";
    let shown = "<calcPr fullPrecision=\"0\"/>";
    let base = file(10.0, "", "", "");
    let total = || set("D1", CellContent::Empty, formula("SUBTOTAL(109,B2:B3)"));
    let stale = |base: &[u8], head: &[u8], step| {
        made(Format::Xlsx, base, Some(head), Edits::Workbook(vec![step]))
    };
    let taken = Edits::Workbook(vec![set("B2", number(10.0), number(12.0))]);
    let solve = |side: &[u8], other: &[u8]| change::mixed(Format::Xlsx, side, other, &taken);
    assert!(stale(&base, &base, total()).is_ok());
    solve(&base, &file(12.0, "", "", "")).unwrap();
    for (third, after, calculates) in [
        (" hidden=\"1\"", "", ""),
        (" ht=\"0\" customHeight=\"1\"", "", ""),
        ("", filter, ""),
        ("", "", "<calcPr iterate=\"1\"/>"),
        ("", "", shown),
    ] {
        let case = format!("{third}{after}{calculates}");
        let head = file(10.0, third, after, calculates);
        assert!(is_moved(&stale(&base, &head, total())), "{case}");
        match solve(&head, &file(12.0, "", "", "")) {
            Err(Refusal::Moved(why)) => assert!(why.contains("C1"), "{case}: {why}"),
            other => panic!("{case}: {other:?}"),
        }
        // A value doesn't care.
        let value = set("D1", CellContent::Empty, number(1.0));
        assert!(stale(&base, &head, value).is_ok(), "{case}");
    }
    // With numbers as they are shown, the format of any cell can change the result.
    let both = file(10.0, "", "", shown);
    assert!(is_moved(&stale(&both, &both, total())));
}

/// What is typed into a cell that isn't there gets the look of its row or its column.
#[test]
fn a_number_in_a_cell_that_is_new_is_read_by_the_format_of_its_column() {
    let file = |columns: &str| {
        let rows = format!(
            "{columns}<sheetData><row r=\"1\"><c r=\"A1\" t=\"inlineStr\"><is><t>Rate</t></is></c>\
             </row><row r=\"3\"><c r=\"B3\"/></row><row r=\"4\" s=\"0\" customFormat=\"1\"/></sheetData>"
        );
        let percent = "<xf numFmtId=\"9\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" \
            applyNumberFormat=\"1\"/></cellXfs>";
        let change = |name: &str, text: String| match name {
            "xl/styles.xml" => text
                .replace("<cellXfs count=\"1\">", "<cellXfs count=\"2\">")
                .replace("</cellXfs>", percent),
            _ => text.replace("<sheetData/>", &rows),
        };
        rewritten(Format::Xlsx, change, None)
    };
    let plain = file("");
    let percent = file("<cols><col min=\"2\" max=\"2\" width=\"9\" style=\"1\"/></cols>");
    let type_in = |base: &[u8], head: Option<&[u8]>, cell: &str, read: &str| {
        let step = SheetEdit::Set {
            sheet: "Sheet1".into(),
            cell: cell.into(),
            seen: CellContent::Empty,
            content: number(5.0),
            number: Some(read.into()),
        };
        made(Format::Xlsx, base, head, Edits::Workbook(vec![step]))
    };
    assert!(type_in(&percent, None, "B9", "0%").is_ok());
    assert!(is_moved(&type_in(&percent, None, "B9", "General")));
    assert!(type_in(&percent, None, "C9", "General").is_ok());
    // The cell itself says that it has none, and so does its row.
    assert!(type_in(&percent, None, "B3", "General").is_ok());
    assert!(type_in(&percent, None, "B4", "General").is_ok());
    // Somebody has given the column that format since.
    assert!(is_moved(&type_in(&plain, Some(&percent), "B9", "General")));
    assert!(type_in(&plain, Some(&percent), "C9", "General").is_ok());
    let format = SheetEdit::FormatCells {
        sheet: "Sheet1".into(),
        range: "B8:B9".into(),
        format: CellFormat {
            number: Some("0.00".into()),
            ..CellFormat::default()
        },
    };
    let format = Edits::Workbook(vec![format]);
    let answer = made(Format::Xlsx, &plain, Some(&percent), format);
    assert!(is_moved(&answer));
    // The app is told, or it would read 5 as 5 and the cell would show 500%.
    let Content::Workbook(book) = seen(Format::Xlsx, TextKind::Text, &percent) else {
        panic!("not a workbook");
    };
    let line = |rows, at, format| Lined {
        sheet: 0,
        rows,
        first: at,
        last: at,
        format,
    };
    assert_eq!(book.lines, [line(true, 4, 0), line(false, 2, 1)]);
    assert_eq!(book.formats[1].number.as_deref(), Some("0%"));
    let cells: Vec<&str> = book.cells[0]
        .cells
        .iter()
        .map(|own| own.at.as_str())
        .collect();
    assert_eq!(cells, ["A1", "B3"]);
}

/// Both add a sheet, and each file gives it a number by chance. The steps after that still know
/// which one is meant.
#[test]
fn a_sheet_that_an_old_edit_adds_is_known_to_its_next_steps() {
    let base = with_costs(vec![("A1", number(1.0))]);
    let theirs = Edits::Workbook(vec![costs("A2", CellContent::Empty, number(2.0))]);
    let head = made(Format::Xlsx, &base, None, theirs).unwrap();
    let new = |cell: &str, content| SheetEdit::Set {
        sheet: "New".into(),
        cell: cell.into(),
        seen: CellContent::Empty,
        content,
        number: None,
    };
    let mine = vec![
        SheetEdit::AddSheet {
            name: "New".into(),
            at: 0,
        },
        new("A1", number(3.0)),
        SheetEdit::MoveSheet {
            sheet: "New".into(),
            to: 2,
        },
        new("A2", number(4.0)),
        costs("A3", CellContent::Empty, number(5.0)),
    ];
    let done = made(Format::Xlsx, &base, Some(&head), Edits::Workbook(mine)).unwrap();
    let held: Vec<_> = cells(&done).into_iter().map(|cell| cell.1).collect();
    assert_eq!(held, [1.0, 2.0, 5.0, 3.0, 4.0].map(number));
}

/// `20` in a cell for dollars is something else than in one for euros.
#[test]
fn a_typed_number_goes_only_into_a_cell_that_shows_it_as_it_was_read() {
    let format = |number: &str| SheetEdit::FormatCells {
        sheet: "Costs".into(),
        range: "A1".into(),
        format: CellFormat {
            number: Some(number.into()),
            ..CellFormat::default()
        },
    };
    let twenty = |read: Option<&str>| SheetEdit::Set {
        sheet: "Costs".into(),
        cell: "A1".into(),
        seen: number(10.0),
        content: number(20.0),
        number: read.map(Into::into),
    };
    let (dollars, euros) = ("\"$\"0.00", "0.00 \"€\"");
    let plain = with_costs(vec![("A1", number(10.0)), ("B1", number(1.0))]);
    let base = made(
        Format::Xlsx,
        &plain,
        None,
        Edits::Workbook(vec![format(dollars)]),
    )
    .unwrap();
    let head = made(
        Format::Xlsx,
        &base,
        None,
        Edits::Workbook(vec![format(euros)]),
    )
    .unwrap();
    let mine = |head: Option<&[u8]>, steps| made(Format::Xlsx, &base, head, Edits::Workbook(steps));
    assert!(is_moved(&mine(Some(&head), vec![twenty(Some(dollars))])));
    // An app that doesn't say how it read the number is asked all the same.
    assert!(is_moved(&mine(Some(&head), vec![twenty(None)])));
    assert!(mine(None, vec![twenty(Some(dollars))]).is_ok());
    assert!(is_moved(&mine(None, vec![twenty(Some(euros))])));
    // After a step of the same edit the cell has that one.
    assert!(mine(None, vec![format("0%"), twenty(Some("0%"))]).is_ok());
    let without = |steps| made(Format::Xlsx, &plain, None, Edits::Workbook(steps));
    assert!(without(vec![twenty(Some("General"))]).is_ok());
    assert!(is_moved(&without(vec![twenty(Some(dollars))])));
    // Nobody has changed that cell, but another one.
    let other = Edits::Workbook(vec![costs("B1", number(1.0), number(2.0))]);
    let other = made(Format::Xlsx, &base, None, other).unwrap();
    assert!(mine(Some(&other), vec![twenty(Some(dollars))]).is_ok());
}

/// One version made of both, as somebody decides between two. The amounts are two rows lower in
/// the current one.
#[test]
fn a_solution_of_both_versions_takes_no_formula_that_reads_other_cells() {
    let word = |text: &str| CellContent::Text(text.into());
    let base = with_costs(vec![
        ("A1", word("Rent")),
        ("B1", number(900.0)),
        ("A2", word("Food")),
        ("B2", number(80.0)),
    ]);
    let change = |steps| made(Format::Xlsx, &base, None, Edits::Workbook(steps)).unwrap();
    let mine = change(vec![set("C3", CellContent::Empty, formula("Costs!B2*5"))]);
    let shifted = change(vec![rows_in_costs("1:2")]);
    let solve = |side: &[u8], other: &[u8], step: SheetEdit| {
        change::mixed(Format::Xlsx, side, other, &Edits::Workbook(vec![step]))
    };
    let refused = |answer: Result<(), Refusal>, words: [&str; 2]| match answer {
        Err(Refusal::Moved(why)) => {
            assert!(words.iter().all(|word| why.contains(word)), "{why}");
        }
        other => panic!("{other:?}"),
    };
    let taken = || set("C3", CellContent::Empty, formula("Costs!B2*5"));
    refused(solve(&shifted, &mine, taken()), ["Sheet1", "C3"]);
    // The other way round: the amounts come into the version with the formula.
    let amounts = costs("B4", CellContent::Empty, number(80.0));
    refused(
        solve(&mine, &shifted, amounts),
        ["Costs", "rows or columns"],
    );
    // A formula comes along only if all that it reads is the same.
    let dearer = change(vec![costs("B2", number(80.0), number(90.0))]);
    refused(solve(&dearer, &mine, taken()), ["Sheet1", "C3"]);
    let wider = change(vec![SheetEdit::SetColumnWidth {
        sheet: "Costs".into(),
        columns: "A".into(),
        width: Some(30.0),
    }]);
    solve(&wider, &mine, taken()).unwrap();
    // One that stays reads what is changed as well as before.
    solve(&mine, &dearer, costs("B2", number(80.0), number(90.0))).unwrap();
    // What isn't read by it doesn't count.
    solve(&shifted, &mine, set("D1", CellContent::Empty, number(1.0))).unwrap();
}

/// Somebody took a slide away and copied another one. Its number isn't given to the copy.
#[test]
fn an_old_edit_knows_a_slide_that_was_removed_from_the_next_one() {
    let blank = blank(Format::Pptx).unwrap();
    let copy = |seen| SlideEdit::DuplicateSlide { seen, slide: 0 };
    let base = made(Format::Pptx, &blank, None, Edits::Deck(vec![copy(1)])).unwrap();
    let theirs = vec![SlideEdit::RemoveSlide { seen: 2, slide: 1 }, copy(1)];
    let head = made(Format::Pptx, &base, None, Edits::Deck(theirs)).unwrap();
    let write = |slide| SlideEdit::Type {
        slide,
        text: 0,
        paragraph: 0,
        seen: String::new(),
        start: 0,
        end: 0,
        new: "Mine".into(),
    };
    let mine = |slide| {
        let edits = Edits::Deck(vec![write(slide)]);
        made(Format::Pptx, &base, Some(&head), edits)
    };
    assert!(is_moved(&mine(1)));
    assert!(mine(0).is_ok());
}

#[test]
fn letters_that_somebody_linked_are_not_typed_over() {
    let base = document(&["one two", "end"]);
    let theirs = vec![WordEdit::Link {
        paragraph: 0,
        seen: "one two".into(),
        start: 0,
        end: 3,
        target: "https://example.org/".into(),
    }];
    let head = made(Format::Docx, &base, None, Edits::Word(theirs)).unwrap();
    let mine = |start: usize, end: usize| {
        let step = WordEdit::Type {
            paragraph: 0,
            seen: "one two".into(),
            start,
            end,
            new: "x".into(),
        };
        made(Format::Docx, &base, Some(&head), Edits::Word(vec![step]))
    };
    assert!(is_moved(&mine(0, 7)) && is_moved(&mine(1, 2)));
    // Other letters, and none.
    assert!(mine(4, 7).is_ok() && mine(7, 7).is_ok());
}

#[test]
fn two_who_fill_the_same_empty_field_do_not_write_it_together() {
    let put = |row, column, value: &str| {
        Edits::Grid(vec![GridEdit::Set {
            row,
            column,
            seen: String::new(),
            value: value.into(),
        }])
    };
    let base = b"Name,Amount\n,10\nb,2\n";
    let head = made(Format::Text, base, None, put(1, 0, "Bob")).unwrap();
    assert_eq!(head, b"Name,Amount\nBob,10\nb,2\n");
    let mine = |head: &[u8], edits| made(Format::Text, base, Some(head), edits);
    assert!(is_moved(&mine(&head, put(1, 0, "Alice"))));
    let head = b"Name,Amount\n,10\nb,3\n";
    assert_eq!(
        mine(head, put(1, 0, "Alice")).unwrap(),
        b"Name,Amount\nAlice,10\nb,3\n"
    );
    // A row on two lines, of which somebody changed one.
    let base = b"Name,Note\na,\"one\ntwo\"\nb,\n";
    let head = b"Name,Note\na,\"one\n2\"\nb,\n";
    let edits = Edits::Grid(vec![GridEdit::Set {
        row: 1,
        column: 0,
        seen: "a".into(),
        value: "x".into(),
    }]);
    assert!(is_moved(&made(Format::Text, base, Some(head), edits)));
}

/// What somebody has put at the end can end in another way than the file did.
#[test]
fn a_row_at_the_end_is_never_joined_to_another() {
    let edit = |base: &str, head: &str, steps| {
        let (base, head) = (base.as_bytes(), head.as_bytes());
        made(Format::Text, base, Some(head), steps)
    };
    let row = GridEdit::InsertRow {
        row: 2,
        values: vec!["c".into(), "3".into()],
    };
    // Whether it goes there depends on both ends.
    for (base, head, wanted) in [
        (
            "n,m\na,1\n",
            "n,m\na,1\nb,2\n",
            Some("n,m\na,1\nb,2\nc,3\n"),
        ),
        ("n,m\na,1\n", "n,m\na,1\nb,2", None),
        ("n,m\na,1", "n,m\na,1\nb,2", None),
        ("n,m\na,1", "n,m\na,1\n", None),
        ("n,m\na,1", "n,m\nb,2\na,1", Some("n,m\nb,2\na,1\nc,3")),
        // The new one ends as the one that it stands behind.
        (
            "n,m\r\na,1\r\n",
            "n,m\r\na,1\r\nb,2\r\n",
            Some("n,m\r\na,1\r\nb,2\r\nc,3\r\n"),
        ),
        ("n,m\r\na,1\r\n", "n,m\na,1\n", None),
        ("n,m\r\na,1\r\n", "n,m\r\na,1\r\nb,2", None),
        // Quotes that somebody left open would take it in, and a row can end on another line.
        ("n,m\na,1\n", "n,m\na,1\nb,\"2\n", None),
        (
            "n,m\na,1\n",
            "n,m\na,1\nb,\"2\n2\"\n",
            Some("n,m\na,1\nb,\"2\n2\"\nc,3\n"),
        ),
        ("n,m\na,1\n", "n,m\na,1\nb,\"2\n2\"", None),
    ] {
        let done = edit(base, head, Edits::Grid(vec![row.clone()]));
        match wanted {
            Some(wanted) => assert_eq!(done.unwrap(), wanted.as_bytes(), "{base:?} {head:?}"),
            None => assert!(is_moved(&done), "{base:?} {head:?} {done:?}"),
        }
    }
    // The last row goes, and what came behind it stays.
    let gone = Edits::Grid(vec![GridEdit::RemoveRow { row: 1 }]);
    let done = edit("n,m\na,1\n", "n,m\na,1\nb,2", gone);
    assert_eq!(done.unwrap(), b"n,m\nb,2");
    // A text: the last line loses its break, or another one comes behind it.
    let typed = |start: usize, seen: &str, new: &str| {
        Edits::Text(vec![TextEdit {
            start,
            end: start + seen.len(),
            seen: seen.into(),
            new: new.into(),
        }])
    };
    assert!(is_moved(&edit("a\nb\n", "a\nb\nc\n", typed(2, "b\n", "B"))));
    assert!(is_moved(&edit("a\nb\n", "a\nb\nc", typed(4, "", "d\n"))));
}

/// Chance that is the same in every run.
fn dice(seed: u64) -> impl FnMut(usize) -> usize {
    let mut number = seed;
    move |most| {
        number ^= number << 13;
        number ^= number >> 7;
        number ^= number << 17;
        (number % most as u64) as usize
    }
}

/// How many rounds a test with chance goes. `AULORA_ORACLE_ROUNDS` makes it longer, by hand.
fn rounds(usual: usize) -> usize {
    let asked = std::env::var("AULORA_ORACLE_ROUNDS").ok();
    asked
        .and_then(|rounds| rounds.parse().ok())
        .unwrap_or(usual)
}

/// A sheet whose rows and columns have names, which no file has.
#[derive(Clone, Debug)]
struct Named {
    rows: Vec<usize>,
    columns: Vec<usize>,
    held: std::collections::BTreeMap<(usize, usize), char>,
}

impl Named {
    fn cell(row: usize, column: usize) -> String {
        format!("{}{}", char::from(b'A' + column as u8), row + 1)
    }

    fn at(&self, row: usize, column: usize) -> Option<char> {
        let name = (self.rows[row], self.columns[column]);
        self.held.get(&name).copied()
    }

    fn put(&mut self, row: usize, column: usize, letter: Option<char>) {
        let name = (self.rows[row], self.columns[column]);
        match letter {
            Some(letter) => self.held.insert(name, letter),
            None => self.held.remove(&name),
        };
    }

    /// Behind the last row that holds something, and behind the last column.
    fn ends(&self) -> (usize, usize) {
        let holds = |row: usize, column: usize| self.at(row, column).is_some();
        let (rows, columns) = (self.rows.len(), self.columns.len());
        let row = (0..rows).rfind(|row| (0..columns).any(|column| holds(*row, column)));
        let column = (0..columns).rfind(|column| (0..rows).any(|row| holds(row, *column)));
        (row.map_or(0, |at| at + 1), column.map_or(0, |at| at + 1))
    }

    /// All that it holds, by the names of cells as they are now.
    fn shown(&self) -> Vec<(String, CellContent)> {
        let mut found = Vec::new();
        for row in 0..self.rows.len() {
            for column in 0..self.columns.len() {
                if let Some(letter) = self.at(row, column) {
                    found.push((Self::cell(row, column), content(Some(letter))));
                }
            }
        }
        found
    }
}

fn content(letter: Option<char>) -> CellContent {
    letter.map_or(CellContent::Empty, |letter| match letter {
        // Formulas look alike to whoever compares rows.
        '1'..='9' => CellContent::Formula(format!("{letter}*1")),
        letter => CellContent::Text(letter.into()),
    })
}

/// Somebody changes a sheet at random, and somebody else has begun one change before that. It has
/// to come to what the second would have done by hand in the newer version, in the very cell that
/// they meant, or be `Moved`.
#[test]
fn whatever_happens_to_a_sheet_an_old_edit_gets_into_its_own_cell_or_nowhere() {
    let mut dice = dice(0x5eed_0101);
    let letters = [
        None,
        None,
        Some('x'),
        Some('x'),
        Some('1'),
        Some('2'),
        Some('a'),
        Some('b'),
    ];
    let blank = blank(Format::Xlsx).unwrap();
    let second = SheetEdit::AddSheet {
        name: "Two".into(),
        at: 1,
    };
    let blank = made(Format::Xlsx, &blank, None, Edits::Workbook(vec![second])).unwrap();
    let (mut kept, mut refused) = (0, 0);
    for round in 0..rounds(60) {
        let (rows, columns) = (2 + dice(3), 1 + dice(3));
        let mut old = Named {
            rows: (0..rows + 1).collect(),
            columns: (0..columns + 1).collect(),
            held: Default::default(),
        };
        let mut steps = Vec::new();
        for row in 0..rows {
            for column in 0..columns {
                let letter = letters[dice(8)];
                old.put(row, column, letter);
                if letter.is_some() {
                    let cell = Named::cell(row, column);
                    steps.push(set(&cell, CellContent::Empty, content(letter)));
                }
            }
        }
        if steps.is_empty() {
            continue;
        }
        let base = made(Format::Xlsx, &blank, None, Edits::Workbook(steps)).unwrap();

        // Rows and columns come, or they go. Both at once can't be seen in a file.
        let (mut new, mut theirs) = (old.clone(), Vec::new());
        let comes = dice(2) == 0;
        for nth in 0..=dice(2) {
            let (last_row, last_column) = new.ends();
            let sheet = || String::from("Sheet1");
            match dice(4) {
                0 if last_row > 0 => {
                    let at = dice(last_row);
                    let rows = (at + 1).to_string();
                    let sheet = sheet();
                    if comes {
                        new.rows.insert(at, 100 + nth);
                        theirs.push(SheetEdit::InsertRows { sheet, rows });
                    } else {
                        new.rows.remove(at);
                        theirs.push(SheetEdit::RemoveRows { sheet, rows });
                    }
                }
                1 if last_column > 0 => {
                    let at = dice(last_column);
                    let columns = char::from(b'A' + at as u8).to_string();
                    let sheet = sheet();
                    if comes {
                        new.columns.insert(at, 100 + nth);
                        theirs.push(SheetEdit::InsertColumns { sheet, columns });
                    } else {
                        new.columns.remove(at);
                        theirs.push(SheetEdit::RemoveColumns { sheet, columns });
                    }
                }
                _ => {
                    let (row, column) = (dice(new.rows.len()), dice(new.columns.len()));
                    let (was, letter) = (new.at(row, column), letters[dice(8)]);
                    let stays = new.rows[row] == row && new.columns[column] == column;
                    // Where some go, nothing new may take the place of one.
                    if comes || (stays && was.is_some()) {
                        let cell = Named::cell(row, column);
                        theirs.push(set(&cell, content(was), content(letter)));
                        new.put(row, column, letter);
                    }
                }
            }
        }
        // What only holds something in rows that went is gone.
        let (left, across) = (new.rows.clone(), new.columns.clone());
        new.held
            .retain(|(row, column), _| left.contains(row) && across.contains(column));
        let head = made(Format::Xlsx, &base, None, Edits::Workbook(theirs.clone())).unwrap();

        let (row, column) = (dice(old.rows.len()), dice(old.columns.len()));
        let (cell, was) = (Named::cell(row, column), old.at(row, column));
        let case = format!("{round}: {old:?} {theirs:?}, then {cell}");
        // A value in that cell, or a formula on another sheet that reads it.
        let reads = dice(3) == 0;
        let step = if reads {
            SheetEdit::Set {
                sheet: "Two".into(),
                cell: "A1".into(),
                seen: CellContent::Empty,
                content: CellContent::Formula(format!("Sheet1!{cell}")),
                number: None,
            }
        } else {
            set(&cell, content(was), content(Some('m')))
        };
        let answer = made(
            Format::Xlsx,
            &base,
            Some(&head),
            Edits::Workbook(vec![step]),
        );
        // Where its row and its column are by now. Behind the last that hold something, all are
        // alike, and no file tells one from the next.
        let ends = old.ends();
        let place = |names: &[usize], at: usize, end: usize| match at < end {
            true => names.iter().position(|name| *name == at),
            false => Some(at),
        };
        let now = (
            place(&new.rows, row, ends.0),
            place(&new.columns, column, ends.1),
        );
        let done = match answer {
            Err(Refusal::Moved(_)) => {
                refused += 1;
                continue;
            }
            Err(why) => panic!("{case}: {why:?}"),
            Ok(done) => done,
        };
        kept += 1;
        assert_eq!(now, (Some(row), Some(column)), "{case}: it has moved");
        let mut found: Vec<_> = cells(&done)
            .into_iter()
            .map(|cell| (cell.0, cell.1))
            .collect();
        if reads {
            let formula = CellContent::Formula(format!("Sheet1!{cell}"));
            assert_eq!(found.pop(), Some(("A1".into(), formula)), "{case}");
            assert_eq!(found, new.shown(), "{case}");
            continue;
        }
        assert_eq!(new.at(row, column), was, "{case}: it holds something else");
        new.put(row, column, Some('m'));
        assert_eq!(found, new.shown(), "{case}");
    }
    assert!(kept > 0 && refused > 0, "{kept} {refused}");
}

/// The same for the rows of a CSV file, and for its fields.
#[test]
fn whatever_happens_to_a_table_an_old_edit_gets_into_its_own_row_or_nowhere() {
    type Row = (usize, [&'static str; 2]);
    let mut dice = dice(0x5eed_0202);
    let words = ["", "", "x", "x", "a", "b", "c"];
    let written = |rows: &[Row]| -> String {
        rows.iter()
            .map(|(_, [first, second])| format!("{first},{second}\n"))
            .collect()
    };
    let (mut kept, mut refused) = (0, 0);
    for round in 0..rounds(3000) {
        let count = 2 + dice(4);
        let old: Vec<Row> = (0..count)
            .map(|name| (name, [words[dice(7)], words[dice(7)]]))
            .collect();
        let (mut new, comes) = (old.clone(), dice(2) == 0);
        for nth in 0..=dice(2) {
            let at = dice(new.len());
            match dice(2) {
                0 if comes => {
                    let at = dice(new.len() + 1);
                    new.insert(at, (100 + nth, [words[dice(7)], words[dice(7)]]));
                }
                0 if new.len() > 1 => drop(new.remove(at)),
                _ => new[at].1[dice(2)] = words[dice(7)],
            }
        }
        let (base, head) = (written(&old), written(&new));
        let (row, column) = (dice(count), dice(2));
        let (step, kind) = match dice(3) {
            0 => (GridEdit::RemoveRow { row }, 0),
            1 => (
                GridEdit::InsertRow {
                    row,
                    values: vec!["m".into(), "m".into()],
                },
                1,
            ),
            _ => (
                GridEdit::Set {
                    row,
                    column,
                    seen: old[row].1[column].into(),
                    value: "m".into(),
                },
                2,
            ),
        };
        let done = |at: usize| {
            let mut rows = new.clone();
            match kind {
                0 => drop(rows.remove(at)),
                1 => rows.insert(at, (200, ["m", "m"])),
                _ => rows[at].1[column] = "m",
            }
            written(&rows)
        };
        let case = format!("{round}: {base:?} {head:?} {step:?}");
        // The row itself if nobody changed it, or the only one that reads the same.
        let own = new.iter().position(|one| *one == old[row]);
        let reads = |rows: &[Row]| -> Vec<usize> {
            let same = rows
                .iter()
                .enumerate()
                .filter(|(_, own)| own.1 == old[row].1);
            same.map(|(at, _)| at).collect()
        };
        let only = match (&reads(&old)[..], &reads(&new)[..]) {
            ([_], [there]) => Some(*there),
            _ => None,
        };
        let edits = Edits::Grid(vec![step]);
        match made(Format::Text, base.as_bytes(), Some(head.as_bytes()), edits) {
            Err(Refusal::Moved(_)) => refused += 1,
            Err(why) => panic!("{case}: {why:?}"),
            Ok(found) => {
                kept += 1;
                let found = String::from_utf8(found).unwrap();
                let wanted: Vec<String> = [own, only].into_iter().flatten().map(done).collect();
                assert!(wanted.contains(&found), "{case}: {found:?}, not {wanted:?}");
            }
        }
    }
    assert!(kept > rounds(3000) / 20 && refused > 0, "{kept} {refused}");
}

#[test]
fn a_large_document_comes_in_parts_that_join() {
    let long = "x".repeat(400_000);
    let bytes = document(&[&long, "two", &long, &long, "five"]);
    let parts = view::view(Format::Docx, TextKind::Text, &bytes).unwrap();
    assert!(parts.len() > 1, "{}", parts.len());
    let first: Content = serde_json::from_slice(&parts[0]).unwrap();
    assert!(matches!(first, Content::Word(word) if !word.styles.is_empty()));
    let all = paragraphs(&bytes);
    assert_eq!(
        (all.len(), all[1].as_str(), all[4].as_str()),
        (5, "two", "five")
    );
}

/// Programs that are no worker: one that isn't there, one that fails at once and one
/// that says something else.
#[cfg(unix)]
#[test]
fn a_worker_that_goes_wrong_is_an_error_and_not_a_wait() {
    let limits = process::Limits {
        memory: 64,
        time: Duration::from_secs(20),
    };
    let file = vec![b'x'; 1 << 20];
    for program in ["/nonexistent/aulora", "/bin/false", "/bin/echo"] {
        let started = std::time::Instant::now();
        let answer = process::run(program.as_ref(), limits, &[b"{}", &file]);
        assert!(answer.is_err(), "{program}");
        assert!(started.elapsed() < Duration::from_secs(10), "{program}");
    }
}

#[test]
fn sections_arrive_as_they_were_sent() {
    let mut sent = Vec::new();
    process::send(&mut sent, &[b"one", b"", b"three"]).unwrap();
    let mut from = sent.as_slice();
    for section in [&b"one"[..], b"", b"three"] {
        assert_eq!(
            process::receive(&mut from).unwrap().as_deref(),
            Some(section)
        );
    }
    assert!(process::receive(&mut from).unwrap().is_none());
    // Cut short, whatever the length claims.
    let mut cut = &[255_u8, 255, 255, 255, 255, 255, 255, 127, 1][..];
    assert!(process::receive(&mut cut).is_err());
    assert!(process::receive(&mut &sent[..5]).is_err());
}
