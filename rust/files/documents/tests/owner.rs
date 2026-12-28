//! Files for a person to open in the real Word, Excel and PowerPoint, which no workflow has. Each
//! was edited in one way, and a page beside them says what to see. LibreOffice reads them first.
//!
//! Most begin as Aulora's own new files. Three are richer, and lie there as they were before too:
//! if a program complains about such an original already, the edit isn't why.

mod common;
mod fixtures;

use aulora_documents::{
    Align, CellContent, CellFormat, Edit, Format, Geometry, Horizontal, Line, ListItem, ListKind,
    Paint, SheetEdit, SlideEdit, TextFormat, WordEdit, blank,
};
use common::*;
use fixtures::{letter, show, workbook};
use serde_json::{Value, json};
use std::{fmt::Write as _, path::Path};

struct Shown {
    /// What it is called, without its number.
    name: &'static str,
    format: Format,
    /// What Aulora has done to it.
    done: &'static str,
    /// What to see in it.
    see: &'static [&'static str],
    before: Vec<u8>,
    after: Vec<u8>,
    /// For LibreOffice, in the words of `looks.py`.
    looks: Value,
    text: Option<&'static str>,
}

fn made(format: Format, bytes: &[u8], edits: &[Edit]) -> Vec<u8> {
    apply(format, bytes, edits).unwrap().bytes
}

/// Steps of the structure, one after another.
fn all<T>(format: Format, bytes: Vec<u8>, edits: Vec<T>, of: fn(T) -> Edit) -> Vec<u8> {
    let each = edits.into_iter().map(of);
    each.fold(bytes, |bytes, edit| made(format, &bytes, &[edit]))
}

// --- Word ---

const LINES: [&str; 6] = [
    "Harbour plan",
    "The new pier opens in May.",
    "Costs",
    "Stone, wood and paint cost less than last year.",
    "Open questions",
    "Who paints the boats?",
];

fn typed(paragraph: usize, text: &str) -> Edit {
    Edit::Word {
        paragraph,
        change: change("", 0, 0, text),
    }
}

/// A new document with these lines, typed one after another.
fn document() -> Vec<u8> {
    let mut bytes = blank(Format::Docx).unwrap();
    for (at, line) in LINES.iter().enumerate() {
        if let Some(before) = at.checked_sub(1) {
            let seen = LINES[before];
            let split = WordEdit::SplitParagraph {
                paragraph: before,
                seen: seen.into(),
                at: seen.chars().count(),
            };
            bytes = made(Format::Docx, &bytes, &[Edit::WordStructure(split)]);
        }
        bytes = made(Format::Docx, &bytes, &[typed(at, line)]);
    }
    bytes
}

fn looks_like(
    paragraph: usize,
    seen: &str,
    style: Option<&str>,
    list: Option<ListItem>,
) -> WordEdit {
    WordEdit::FormatParagraph {
        paragraph,
        seen: seen.into(),
        style: style.map(str::to_owned),
        align: None,
        list,
        no_list: false,
    }
}

/// Where words are in a line.
fn part(line: &str, words: &str) -> (usize, usize) {
    let at = line.find(words).expect(words);
    let start = line[..at].chars().count();
    (start, start + words.chars().count())
}

fn painted(paragraph: usize, words: &str, format: TextFormat) -> WordEdit {
    let (start, end) = part(LINES[paragraph], words);
    WordEdit::FormatText {
        paragraph,
        seen: LINES[paragraph].into(),
        start,
        end,
        format,
        clear: false,
    }
}

fn headed() -> Vec<u8> {
    let headings = vec![
        looks_like(0, LINES[0], Some("Title"), None),
        looks_like(2, LINES[2], Some("Heading1"), None),
        looks_like(4, LINES[4], Some("Heading1"), None),
    ];
    all(Format::Docx, document(), headings, Edit::WordStructure)
}

fn with_table() -> Vec<u8> {
    let last = LINES.len() - 1;
    let table = vec![
        WordEdit::InsertTable {
            paragraph: last,
            seen: LINES[last].into(),
            rows: 2,
            columns: 2,
        },
        WordEdit::InsertRow {
            table: 0,
            seen: 2,
            row: 2,
        },
        WordEdit::InsertColumn {
            table: 0,
            seen: 2,
            column: 2,
        },
    ];
    let mut bytes = all(Format::Docx, headed(), table, Edit::WordStructure);
    let cells = [
        "Boat", "Length", "Colour", "Heron", "9 m", "Blue", "Gull", "7 m", "White",
    ];
    for (at, cell) in cells.iter().enumerate() {
        bytes = made(Format::Docx, &bytes, &[typed(last + 1 + at, cell)]);
    }
    bytes
}

fn letter_edited(before: &[u8]) -> Vec<u8> {
    let texts = paragraphs(before);
    let at = |text: &str| texts.iter().position(|p| p.text == text).expect(text);
    let last = at(letter::LAST);
    let bytes = made(
        Format::Docx,
        before,
        &[word(before, at(letter::FIRST), "spring", "autumn")],
    );
    let (start, end) = part(letter::LAST, "third page");
    let steps = vec![
        WordEdit::FormatText {
            paragraph: last,
            seen: letter::LAST.into(),
            start,
            end,
            format: TextFormat {
                bold: Some(true),
                color: Some("C00000".into()),
                ..TextFormat::default()
            },
            clear: false,
        },
        WordEdit::InsertRow {
            table: 0,
            seen: 2,
            row: 1,
        },
    ];
    all(Format::Docx, bytes, steps, Edit::WordStructure)
}

fn words() -> Vec<Shown> {
    let format = Format::Docx;
    let new = |name, done, see: &'static [&'static str], after: Vec<u8>, looks, text| Shown {
        name,
        format,
        done,
        see,
        before: blank(format).unwrap(),
        after,
        looks,
        text,
    };
    let bold = TextFormat {
        bold: Some(true),
        color: Some("C00000".into()),
        ..TextFormat::default()
    };
    let large = TextFormat {
        italic: Some(true),
        size: Some(36),
        ..TextFormat::default()
    };
    let parts = vec![painted(1, "new pier", bold), painted(3, "paint", large)];
    let item = |kind| Some(ListItem { kind, level: 0 });
    let lists = vec![
        looks_like(3, LINES[3], None, item(ListKind::Number)),
        looks_like(4, LINES[4], None, item(ListKind::Number)),
        looks_like(5, LINES[5], None, item(ListKind::Bullet)),
    ];
    let (start, end) = part(LINES[1], "new pier");
    let link = vec![WordEdit::Link {
        paragraph: 1,
        seen: LINES[1].into(),
        start,
        end,
        target: "https://example.org/pier".into(),
    }];
    let before = letter::letter();
    vec![
        new(
            "Word, a new file",
            "Made a new, empty document.",
            &["One empty page."],
            blank(format).unwrap(),
            json!([]),
            None,
        ),
        new(
            "Word, text and headings",
            "Typed six lines, and made a title and two headings of three of them.",
            &[
                "“Harbour plan” is a large title.",
                "“Costs” and “Open questions” are headings, also in the navigation pane.",
            ],
            headed(),
            json!([{"text": "Harbour plan", "bold": true, "size": 28}]),
            Some("The new pier opens in May."),
        ),
        new(
            "Word, a part of a line",
            "Changed how two words in the middle of a line look.",
            &[
                "“new pier” is bold and dark red, and the rest of its line isn’t.",
                "“paint” is italic and larger than the words beside it.",
            ],
            all(format, headed(), parts, Edit::WordStructure),
            json!([{"text": "new pier", "bold": true, "color": 0xC00000},
                   {"text": "paint", "italic": true, "size": 18}]),
            Some("The new pier opens in May."),
        ),
        new(
            "Word, lists",
            "Made a numbered list of two lines and a list with a mark of another.",
            &[
                "The line about stone, wood and paint begins with 1. and “Open questions” with 2.",
                "“Who paints the boats?” has a round mark in front of it.",
                "Enter at the end of a line goes on with its list.",
            ],
            all(format, document(), lists, Edit::WordStructure),
            json!([{"paragraph": LINES[3], "label": "1."}, {"paragraph": LINES[4], "label": "2."}]),
            Some("Who paints the boats?"),
        ),
        new(
            "Word, a table",
            "Added a table of two by two, then a row and a column, and filled its cells.",
            &[
                "A table with three rows and three columns, with lines around each cell.",
                "Its first row says Boat, Length, Colour.",
            ],
            with_table(),
            json!([{"table": 0, "rows": 3, "columns": 3}]),
            Some("Heron"),
        ),
        new(
            "Word, a link",
            "Let two words lead to a page.",
            &[
                "“new pier” is blue and underlined.",
                "It leads to https://example.org/pier. Point at it to see that.",
            ],
            all(format, headed(), link, Edit::WordStructure),
            json!([{"text": "new pier", "underline": true}]),
            Some("The new pier opens in May."),
        ),
        Shown {
            name: "Word, a letter with everything",
            format,
            done: "Typed “autumn” for “spring” on page 1, added an empty row to the table on page 2, and made “third \
                   page” on page 3 bold and red. Nothing else was changed.",
            see: &[
                "Three pages with the header “Ridgeline header”.",
                "On page 1 Mira’s comment “Which costs?” and the footnote “Audited in June.” are still there.",
                "On page 2 a small table is still inside the large one, and a small coloured picture is under both.",
            ],
            after: letter_edited(&before),
            before,
            looks: json!([{"text": "third page", "bold": true, "color": 0xC00000}]),
            text: Some("opened in autumn"),
        },
    ]
}

// --- Excel ---

fn cells(mut bytes: Vec<u8>, sheet: &str, cells: &[(&str, CellContent)]) -> Vec<u8> {
    for (at, content) in cells {
        let edit = set(&bytes, sheet, at, content.clone());
        bytes = made(Format::Xlsx, &bytes, &[edit]);
    }
    bytes
}

fn sheeted(bytes: Vec<u8>, edits: Vec<SheetEdit>) -> Vec<u8> {
    all(Format::Xlsx, bytes, edits, Edit::SheetStructure)
}

const SHEET: &str = "Sheet1";

/// Three boats with their price, and what all of them cost.
fn boats() -> Vec<u8> {
    let number = CellContent::Number;
    cells(
        blank(Format::Xlsx).unwrap(),
        SHEET,
        &[
            ("A1", text("Boat")),
            ("B1", text("Price")),
            ("A2", text("Heron")),
            ("B2", number(1250.5)),
            ("A3", text("Gull")),
            ("B3", number(900.0)),
            ("A4", text("Tern")),
            ("B4", number(349.5)),
            ("A5", text("All")),
            ("B5", formula("SUM(B2:B4)")),
        ],
    )
}

fn shaped(range: &str, format: CellFormat) -> SheetEdit {
    SheetEdit::FormatCells {
        sheet: SHEET.into(),
        range: range.into(),
        format,
    }
}

fn numbered(range: &str, number: &str) -> SheetEdit {
    let format = CellFormat {
        number: Some(number.into()),
        ..CellFormat::default()
    };
    shaped(range, format)
}

fn formatted() -> Vec<u8> {
    let bytes = cells(
        boats(),
        SHEET,
        &[
            ("C1", text("Share")),
            ("C2", CellContent::Number(0.5)),
            ("D1", text("Built")),
            // 28 December 2026.
            ("D2", CellContent::Number(46_384.0)),
        ],
    );
    let head = CellFormat {
        bold: Some(true),
        size: Some(14.0),
        color: Some("FFFFFF".into()),
        fill: Some("1A73E8".into()),
        align: Some(Horizontal::Center),
        ..CellFormat::default()
    };
    sheeted(
        bytes,
        vec![
            shaped("A1:D1", head),
            numbered("B2:B5", "#,##0.00 \"€\""),
            numbered("C2", "0%"),
            numbered("D2", "yyyy-mm-dd"),
            SheetEdit::SetColumnWidth {
                sheet: SHEET.into(),
                columns: "A:D".into(),
                width: Some(20.0),
            },
            SheetEdit::SetRowHeight {
                sheet: SHEET.into(),
                rows: "1".into(),
                height: Some(30.0),
            },
        ],
    )
}

fn joined() -> Vec<u8> {
    let row = SheetEdit::InsertRows {
        sheet: SHEET.into(),
        rows: "1".into(),
    };
    let bytes = cells(
        sheeted(boats(), vec![row]),
        SHEET,
        &[("A1", text("Boats of the harbour"))],
    );
    let head = CellFormat {
        bold: Some(true),
        align: Some(Horizontal::Center),
        ..CellFormat::default()
    };
    let one = SheetEdit::MergeCells {
        sheet: SHEET.into(),
        range: "A1:D1".into(),
    };
    sheeted(bytes, vec![one, shaped("A1:D1", head)])
}

fn rearranged() -> Vec<u8> {
    let boats = || "Year's boats".to_owned();
    let bytes = sheeted(
        boats_and_summary(),
        vec![
            SheetEdit::RenameSheet {
                sheet: SHEET.into(),
                name: boats(),
            },
            SheetEdit::InsertRows {
                sheet: boats(),
                rows: "3".into(),
            },
            SheetEdit::MoveSheet {
                sheet: "Summary".into(),
                to: 0,
            },
        ],
    );
    let new = [("A3", text("Swift")), ("B3", CellContent::Number(500.0))];
    cells(bytes, &boats(), &new)
}

fn boats_and_summary() -> Vec<u8> {
    let bytes = sheeted(
        boats(),
        vec![SheetEdit::AddSheet {
            name: "Summary".into(),
            at: 1,
        }],
    );
    cells(
        bytes,
        "Summary",
        &[("A1", text("All boats")), ("B1", formula("Sheet1!B5"))],
    )
}

fn books() -> Vec<Shown> {
    let format = Format::Xlsx;
    let new = |name, done, see: &'static [&'static str], after: Vec<u8>, looks| Shown {
        name,
        format,
        done,
        see,
        before: blank(format).unwrap(),
        after,
        looks,
        text: None,
    };
    let before = workbook::budget();
    let units = set(&before, "Costs", "B7", CellContent::Number(12.0));
    vec![
        new(
            "Excel, a new file",
            "Made a new, empty workbook.",
            &["One empty sheet, called Sheet1."],
            blank(format).unwrap(),
            json!([{"sheets": ["Sheet1"]}]),
        ),
        new(
            "Excel, values and a formula",
            "Typed three boats with their prices, and a sum under them.",
            &[
                "B5 shows 2500, and its formula is =SUM(B2:B4).",
                "Another price in B2 changes B5 at once.",
            ],
            boats(),
            json!([{"sheet": "Sheet1", "cell": "B5", "value": 2500}]),
        ),
        new(
            "Excel, formats",
            "Gave cells colours, a size and formats for money, percent and a day, and made columns and a row larger.",
            &[
                "The first row is white and bold on blue, in the middle of its cells, and higher than the others.",
                "The prices have two decimals and €, such as 1,250.50 € (or 1.250,50 €, as your computer writes it).",
                "C2 shows 50%, and D2 shows 2026-12-28.",
                "No column shows ### instead of its numbers.",
            ],
            formatted(),
            json!([{"sheet": "Sheet1", "cell": "A1", "bold": true, "fill": 0x1A73E8, "align": "CENTER"},
                   {"sheet": "Sheet1", "cell": "B2", "shown": "1,250.50 €"},
                   {"sheet": "Sheet1", "cell": "C2", "shown": "50%"},
                   {"sheet": "Sheet1", "cell": "D2", "shown": "2026-12-28"}]),
        ),
        new(
            "Excel, cells as one",
            "Added a row on top, and showed four of its cells as one.",
            &[
                "“Boats of the harbour” stands in the middle over the columns A to D, in one wide cell.",
                "B6 still shows 2500, and its formula is =SUM(B3:B5).",
            ],
            joined(),
            json!([{"sheet": "Sheet1", "cell": "A1", "bold": true, "align": "CENTER"},
                   {"sheet": "Sheet1", "cell": "B6", "value": 2500}]),
        ),
        new(
            "Excel, sheets and rows",
            "Renamed the sheet with the boats, added a boat between the others, and put the sheet Summary first.",
            &[
                "Two sheets: Summary, and then Year's boats.",
                "B1 of Summary shows 3000. Its formula leads to 'Year's boats' and not to #REF!.",
            ],
            rearranged(),
            json!([{"sheets": ["Summary", "Year's boats"]},
                   {"sheet": "Summary", "cell": "B1", "value": 3000}]),
        ),
        Shown {
            name: "Excel, a budget with a chart",
            format,
            done: "Typed 12 for 10 into B7 of the sheet Costs. Nothing else was changed.",
            see: &[
                "A chart with three columns is beside the costs.",
                "B2 of the sheet Summary shows 60, and B3 shows 600.",
                "The name FixedCosts is still there, under Formulas and Name Manager.",
            ],
            after: made(format, &before, &[units]),
            before,
            looks: json!([{"sheet": "Summary", "cell": "B2", "value": 60},
                          {"sheet": "Summary", "cell": "B3", "value": 600}]),
            text: None,
        },
    ]
}

// --- PowerPoint ---

fn on_slide(slide: usize, shape: usize, text: &str) -> Edit {
    Edit::Slide {
        slide,
        shape,
        paragraph: 0,
        change: change("", 0, 0, text),
    }
}

fn slided(bytes: Vec<u8>, edits: Vec<SlideEdit>) -> Vec<u8> {
    all(Format::Pptx, bytes, edits, Edit::SlideStructure)
}

/// Three slides: a title, and two with a heading and a text.
fn talk() -> Vec<u8> {
    let add = |seen| SlideEdit::AddSlide {
        seen,
        at: seen,
        layout: 1,
    };
    let bytes = slided(blank(Format::Pptx).unwrap(), vec![add(1), add(2)]);
    let texts = [
        on_slide(0, 0, "The harbour"),
        on_slide(0, 1, "What changes this year"),
        on_slide(1, 0, "The pier"),
        on_slide(1, 1, "It opens in May."),
        on_slide(2, 0, "The boats"),
        on_slide(2, 1, "Three of them are new."),
    ];
    let each = texts.into_iter();
    each.fold(bytes, |bytes, edit| made(Format::Pptx, &bytes, &[edit]))
}

fn shuffled() -> Vec<u8> {
    slided(
        talk(),
        vec![
            SlideEdit::MoveSlide {
                seen: 3,
                from: 2,
                to: 1,
            },
            SlideEdit::DuplicateSlide { seen: 3, slide: 1 },
            SlideEdit::RemoveSlide { seen: 4, slide: 3 },
        ],
    )
}

fn repainted(before: &[u8]) -> Vec<u8> {
    let red = || Paint::Solid {
        color: "CC0000".into(),
    };
    let place = |x, y| Geometry {
        x,
        y,
        width: 2_000_000,
        height: 1_000_000,
        ..Geometry::default()
    };
    slided(
        before.to_vec(),
        vec![
            SlideEdit::PlaceShape {
                slide: 0,
                shape: 10,
                seen: Some(place(500_000, 3_000_000)),
                geometry: place(3_200_000, 3_100_000),
            },
            SlideEdit::StyleShape {
                slide: 0,
                shape: 10,
                fill: Some(red()),
                line: Some(Line {
                    paint: Some(Paint::Solid {
                        color: "202124".into(),
                    }),
                    width: Some(38_100),
                }),
            },
        ],
    )
}

fn talks() -> Vec<Shown> {
    let format = Format::Pptx;
    let new = |name, done, see: &'static [&'static str], after: Vec<u8>, looks, text| Shown {
        name,
        format,
        done,
        see,
        before: blank(format).unwrap(),
        after,
        looks,
        text,
    };
    let words = SlideEdit::FormatText {
        slide: 1,
        text: 1,
        paragraph: 0,
        seen: "It opens in May.".into(),
        start: 12,
        end: 15,
        format: TextFormat {
            bold: Some(true),
            color: Some("C00000".into()),
            ..TextFormat::default()
        },
        clear: false,
    };
    let middle = SlideEdit::FormatParagraph {
        slide: 2,
        text: 1,
        paragraph: 0,
        seen: "Three of them are new.".into(),
        align: Some(Align::Right),
        level: None,
        list: None,
        no_list: false,
    };
    let before = show::show();
    vec![
        new(
            "PowerPoint, a new file",
            "Made a new, empty presentation.",
            &["One slide with room for a title and a line under it."],
            blank(format).unwrap(),
            json!([{"slides": 1}]),
            None,
        ),
        new(
            "PowerPoint, slides and text",
            "Added two slides and typed into all three.",
            &[
                "Three slides: The harbour, The pier, The boats. Each has a line of text under its title.",
                "New Slide offers three layouts.",
            ],
            talk(),
            json!([{"slides": 3}, {"titles": ["The harbour", "The pier", "The boats"]}]),
            Some("It opens in May."),
        ),
        new(
            "PowerPoint, a part of a line",
            "Changed how one word looks, and put a line to the right.",
            &[
                "On slide 2 only “May” is bold and dark red.",
                "On slide 3 “Three of them are new.” stands at the right side.",
            ],
            slided(talk(), vec![words, middle]),
            json!([{"slide": 1, "text": "May", "bold": true, "color": 0xC00000}]),
            Some("Three of them are new."),
        ),
        new(
            "PowerPoint, the order of slides",
            "Moved the slide about the boats to the front of the one about the pier, copied it, and deleted the one \
             about the pier.",
            &["Three slides: The harbour, The boats, The boats. None is about the pier."],
            shuffled(),
            json!([{"slides": 3}, {"titles": ["The harbour", "The boats", "The boats"]}]),
            Some("Three of them are new."),
        ),
        Shown {
            name: "PowerPoint, slides with everything",
            format,
            done: "Moved the box on slide 1 to the right, and made it red with a thick dark line. Nothing else was \
                   changed.",
            see: &[
                "Three slides in two sections, One and Two.",
                "On slide 1 a table with North and South, a picture and a group are where they were in the original.",
                "Slide 1 has the note “Say this.”, and slides fade into each other.",
            ],
            after: repainted(&before),
            before,
            looks: json!([{"slides": 3}, {"slide": 0, "shape": "Box", "fill": 0xCC0000},
                          {"slide": 0, "notes": "Say this."}]),
            text: Some("North"),
        },
    ]
}

// --- The folder ---

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
}

const HEAD: &str = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>Files to open</title><style>\
    body{font:16px/1.5 system-ui,sans-serif;max-width:52rem;margin:2rem auto;padding:0 1rem;color:#202124;\
    background:#fff}li{margin:.4rem 0}section{border-top:1px solid #9aa0a6;padding:.5rem 0}h2{font-size:1.1rem}\
    </style></head><body><h1>Files to open in Word, Excel and PowerPoint</h1>\
    <p>Aulora has changed each of these files in one way. Nobody has opened them in the real programs yet, only in \
    LibreOffice.</p><ol>\
    <li>Unpack this folder, and open the files one after another.</li>\
    <li><strong>No program may say that a file is damaged, or offer to repair it.</strong> That is the most important \
    thing. If one does, please note the number and what it says, and go on with the next.</li>\
    <li>Compare what you see with what is written here.</li>\
    <li>Save one file of each program under another name, and open that again.</li></ol>\
    <p>Three files have their original beside them. If a program complains about that one too, please say so: then \
    our sample is wrong, and not the change.</p><p>Tell us the numbers that aren’t right, and with which program and \
    version you looked. “All fine” is an answer too.</p>";

/// The page, and the files' names in its order.
fn page(all: &[Shown]) -> (String, Vec<String>) {
    let (mut page, mut names) = (HEAD.to_owned(), vec![]);
    for (at, own) in all.iter().enumerate() {
        let name = format!("{:02} {}.{}", at + 1, own.name, own.format.as_str());
        let see = own.see.iter();
        let see: String = see
            .map(|see| format!("<li>{}</li>", escaped(see)))
            .collect();
        let link = |name: &str, words: &str| {
            let to = escaped(&name.replace(' ', "%20"));
            format!("<a href=\"{to}\">{}</a>", escaped(words))
        };
        let original = is_rich(own).then(|| {
            let name = original(&name);
            format!(" ({})", link(&name, "the original"))
        });
        let _ = write!(
            page,
            "<section><h2>{}{}</h2><p><strong>What Aulora did:</strong> {}</p>\
             <p><strong>What to see:</strong></p><ul>{see}</ul></section>",
            link(&name, &name),
            original.unwrap_or_default(),
            escaped(own.done),
        );
        names.push(name);
    }
    page.push_str("</body></html>\n");
    (page, names)
}

/// One that didn't begin as a new file.
fn is_rich(own: &Shown) -> bool {
    own.before != blank(own.format).unwrap()
}

fn original(name: &str) -> String {
    let (stem, ending) = name.rsplit_once('.').unwrap();
    format!("{stem}, the original.{ending}")
}

fn every() -> Vec<Shown> {
    [words(), books(), talks()].into_iter().flatten().collect()
}

/// Each edit is checked by the engine itself while it is made, so this alone finds one that is
/// refused.
#[test]
fn every_file_is_made_and_the_page_leads_to_each() {
    let all = every();
    let (page, names) = page(&all);
    assert_eq!(all.iter().filter(|own| is_rich(own)).count(), 3);
    for (own, name) in all.iter().zip(&names) {
        assert!(own.format.check(&own.after).is_ok(), "{name}");
        assert!(
            page.contains(&format!("href=\"{}\"", name.replace(' ', "%20"))),
            "{name}"
        );
        assert!(!own.see.is_empty(), "{name}");
    }
}

#[test]
#[ignore = "writes to AULORA_OWNER_OUT"]
fn write_the_folder() {
    let root = std::env::var("AULORA_OWNER_OUT").expect("AULORA_OWNER_OUT");
    let (files, cases) = (
        Path::new(&root).join("files"),
        Path::new(&root).join("cases"),
    );
    std::fs::create_dir_all(&files).unwrap();
    let all = every();
    let (page, names) = page(&all);
    std::fs::write(files.join("Open this first.html"), page).unwrap();
    for (at, (own, name)) in all.iter().zip(&names).enumerate() {
        std::fs::write(files.join(name), &own.after).unwrap();
        if is_rich(own) {
            std::fs::write(files.join(original(name)), &own.before).unwrap();
        }
        // The same for LibreOffice, in the form that `office.py` reads.
        let kind = own.format.as_str();
        let case = cases.join(format!("open-{:02}", at + 1));
        std::fs::create_dir_all(&case).unwrap();
        let (before, after) = (format!("before.{kind}"), format!("after.{kind}"));
        std::fs::write(case.join(&before), &own.before).unwrap();
        std::fs::write(case.join(&after), &own.after).unwrap();
        let mut expect = json!({ "looks": own.looks });
        if let Some(text) = own.text {
            expect["text"] = text.into();
        }
        let said = json!({"kind": kind, "before": before, "after": after, "expect": expect});
        std::fs::write(case.join("case.json"), said.to_string()).unwrap();
    }
}
