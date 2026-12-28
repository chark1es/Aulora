//! The wire's words against the engines', and the worker process when it goes wrong.
use super::*;
use aulora_api::documents::{
    Align, Block, CellContent, CellFormat, CellResult, Content, Geometry, GridEdit, Horizontal,
    Line, ListItem, ListKind, Mark, Paint, Point, Quad, SheetEdit, SlideEdit, TextEdit, TextFormat,
    WordEdit,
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
    use std::io::{Cursor, Read as _, Write as _};
    use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};
    let blank = blank(format).unwrap();
    let mut old = ZipArchive::new(Cursor::new(blank)).unwrap();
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
