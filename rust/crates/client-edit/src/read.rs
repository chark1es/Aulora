//! A document from the server's answer, for a client that only shows it and has to be small.
//!
//! The compiler writes a decoder for each type of a document. In the browser these weighed
//! more than everything that draws one, because the tag of [`Content`] stands beside what it
//! holds, and each decoder was there twice. This reads the answer by hand instead. Whatever
//! [`look`](crate::look) and a client that only reads don't need stays empty: where a shape
//! is, how wide a column is, where a link leads, what a picture shows, and why something can't be
//! edited. So nothing that edits may use it.
use aulora_api::documents::{
    Block, Cell, CellContent, CellFormat, CellResult, Cells, Content, Deck, Grid, Line, ListItem,
    ListKind, Paragraph, Run, Shape, ShapeKind, Sheet, Slide, SlideParagraph, Style, Table,
    TableCell, TableRow, Text, TextFormat, TextKind, Word, Workbook,
};
use serde_json::Value;

/// `None` if it is something that isn't read here, such as a PDF.
pub fn content(answer: &Value) -> Option<Content> {
    let holds = &answer["holds"];
    Some(match answer["kind"].as_str()? {
        "word" => Content::Word(Word {
            styles: all(holds, "styles", style),
            blocks: all(holds, "blocks", block),
        }),
        "workbook" => Content::Workbook(Workbook {
            sheets: all(holds, "sheets", sheet),
            formats: all(holds, "formats", cell_format),
            cells: all(holds, "cells", cells),
            lines: vec![],
            from_1904: is(holds, "from1904"),
        }),
        "deck" => Content::Deck(Deck {
            slides: all(holds, "slides", slide),
            ..Deck::default()
        }),
        "text" => Content::Text(Text {
            kind: TextKind::default(),
            text: all(holds, "text", string),
        }),
        "grid" => Content::Grid(Grid {
            rows: all(holds, "rows", |row| {
                row.as_array()
                    .map(|cells| cells.iter().map(string).collect())
                    .unwrap_or_default()
            }),
        }),
        _ => return None,
    })
}

fn all<T>(of: &Value, name: &str, one: fn(&Value) -> T) -> Vec<T> {
    let found = of[name].as_array();
    found.map_or_else(Vec::new, |found| found.iter().map(one).collect())
}

fn string(of: &Value) -> String {
    of.as_str().unwrap_or_default().to_owned()
}

fn text(of: &Value, name: &str) -> String {
    string(&of[name])
}

fn maybe(of: &Value, name: &str) -> Option<String> {
    of[name].as_str().map(str::to_owned)
}

fn is(of: &Value, name: &str) -> bool {
    of[name] == true
}

fn number(of: &Value, name: &str) -> Option<usize> {
    usize::try_from(of[name].as_u64()?).ok()
}

/// A level and the like, which is never large.
fn small(of: &Value, name: &str) -> Option<u8> {
    u8::try_from(of[name].as_u64()?).ok()
}

fn text_format(of: &Value) -> TextFormat {
    TextFormat {
        bold: of["bold"].as_bool(),
        italic: of["italic"].as_bool(),
        underline: of["underline"].as_bool(),
        strike: of["strike"].as_bool(),
        ..TextFormat::default()
    }
}

fn run(of: &Value) -> Run {
    Run {
        start: number(of, "start").unwrap_or_default(),
        end: number(of, "end").unwrap_or_default(),
        format: text_format(&of["format"]),
    }
}

fn list_kind(of: &Value) -> Option<ListKind> {
    Some(match of.as_str()? {
        "number" => ListKind::Number,
        "check" => ListKind::Check,
        _ => ListKind::Bullet,
    })
}

// Documents.

fn style(of: &Value) -> Style {
    Style {
        id: text(of, "id"),
        name: text(of, "name"),
        kind: text(of, "kind"),
        based_on: maybe(of, "basedOn"),
        heading: small(of, "heading"),
        format: text_format(&of["format"]),
    }
}

fn block(of: &Value) -> Block {
    match of["block"].as_str() {
        Some("paragraph") => Block::Paragraph(Paragraph {
            index: number(of, "index").unwrap_or_default(),
            text: text(of, "text"),
            locked: vec![],
            runs: all(of, "runs", run),
            links: vec![],
            style: maybe(of, "style"),
            align: None,
            list: list_kind(&of["list"]["kind"]).map(|kind| ListItem {
                kind,
                level: small(&of["list"], "level").unwrap_or_default(),
            }),
        }),
        Some("table") => Block::Table(Table {
            index: number(of, "index").unwrap_or_default(),
            rows: all(of, "rows", |row| TableRow {
                cells: all(row, "cells", |cell| TableCell {
                    span: cell["span"]
                        .as_u64()
                        .and_then(|span| u32::try_from(span).ok())
                        .unwrap_or(1),
                    continues: is(cell, "continues"),
                    blocks: all(cell, "blocks", block),
                }),
            }),
        }),
        _ => Block::Other,
    }
}

// Presentations.

fn slide(of: &Value) -> Slide {
    Slide {
        hidden: is(of, "hidden"),
        layout: None,
        notes: false,
        background: None,
        shapes: all(of, "shapes", shape),
    }
}

fn shape(of: &Value) -> Shape {
    Shape {
        id: 0,
        name: text(of, "name"),
        kind: match of["kind"].as_str() {
            Some("picture") => ShapeKind::Picture,
            Some("connector") => ShapeKind::Connector,
            Some("table") => ShapeKind::Table,
            Some("frame") => ShapeKind::Frame,
            Some("group") => ShapeKind::Group,
            _ => ShapeKind::Shape,
        },
        placeholder: maybe(of, "placeholder"),
        geometry: None,
        inherited: false,
        grouped: false,
        fill: None,
        shade: None,
        image: None,
        line: Line::default(),
        text: number(of, "text"),
        paragraphs: all(of, "paragraphs", |own| SlideParagraph {
            text: text(own, "text"),
            locked: vec![],
            runs: all(own, "runs", run),
            align: None,
            level: small(own, "level").unwrap_or_default(),
            list: list_kind(&own["list"]),
        }),
    }
}

// Tables.

fn sheet(of: &Value) -> Sheet {
    Sheet {
        name: text(of, "name"),
        hidden: is(of, "hidden"),
        cells: is(of, "cells"),
        columns: vec![],
        rows: vec![],
        merged: vec![],
        frozen: (0, 0),
    }
}

fn cell_format(of: &Value) -> CellFormat {
    CellFormat {
        number: maybe(of, "number"),
        bold: of["bold"].as_bool(),
        italic: of["italic"].as_bool(),
        underline: of["underline"].as_bool(),
        strike: of["strike"].as_bool(),
        ..CellFormat::default()
    }
}

fn cells(of: &Value) -> Cells {
    Cells {
        // Without its sheet it belongs to none.
        sheet: number(of, "sheet").unwrap_or(usize::MAX),
        cells: all(of, "cells", |cell| Cell {
            at: text(cell, "at"),
            holds: cell_content(&cell["holds"]),
            result: cell_result(&cell["result"]),
            format: cell["format"]
                .as_u64()
                .and_then(|format| u32::try_from(format).ok())
                .unwrap_or_default(),
        }),
        parted: vec![],
    }
}

fn cell_content(of: &Value) -> CellContent {
    let value = &of["value"];
    match of["type"].as_str() {
        Some("empty") => CellContent::Empty,
        Some("number") => value
            .as_f64()
            .map_or(CellContent::Unreadable, CellContent::Number),
        Some("text") => CellContent::Text(string(value)),
        Some("bool") => CellContent::Bool(*value == true),
        Some("formula") => CellContent::Formula(string(value)),
        Some("error") => CellContent::Error(string(value)),
        _ => CellContent::Unreadable,
    }
}

fn cell_result(of: &Value) -> Option<CellResult> {
    Some(match of["is"].as_str()? {
        "known" => CellResult::Known {
            value: cell_content(&of["value"]),
            differs: all(of, "differs", string),
        },
        _ => CellResult::Unknown {
            why: text(of, "why"),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::documents::{Geometry, Locked, Pdf};
    use serde_json::json;

    /// The same as the decoder of the wire has it.
    fn same(content: &Content) {
        let answer = serde_json::to_value(content).unwrap();
        assert_eq!(super::content(&answer).as_ref(), Some(content));
        assert_eq!(serde_json::from_value::<Content>(answer).unwrap(), *content);
    }

    fn marked() -> TextFormat {
        TextFormat {
            bold: Some(true),
            italic: Some(false),
            underline: Some(true),
            strike: None,
            ..TextFormat::default()
        }
    }

    fn runs() -> Vec<Run> {
        vec![Run {
            start: 2,
            end: 5,
            format: marked(),
        }]
    }

    fn paragraph(text: &str, list: Option<ListItem>) -> Paragraph {
        Paragraph {
            index: 3,
            text: text.into(),
            locked: vec![],
            runs: runs(),
            links: vec![],
            style: Some("Heading2".into()),
            align: None,
            list,
        }
    }

    #[test]
    fn a_document_is_read_as_the_wire_has_it() {
        let item = |kind| Some(ListItem { kind, level: 2 });
        let cell = |continues, blocks| TableCell {
            span: 2,
            continues,
            blocks,
        };
        same(&Content::Word(Word {
            styles: vec![Style {
                id: "Heading2".into(),
                name: "heading 2".into(),
                kind: "paragraph".into(),
                based_on: Some("Normal".into()),
                heading: Some(2),
                format: marked(),
            }],
            blocks: vec![
                Block::Paragraph(paragraph("Über den Grat", None)),
                Block::Paragraph(paragraph("Tar", item(ListKind::Bullet))),
                Block::Paragraph(paragraph("Rope", item(ListKind::Number))),
                Block::Paragraph(paragraph("Skis", item(ListKind::Check))),
                Block::Other,
                Block::Table(Table {
                    index: 1,
                    rows: vec![TableRow {
                        cells: vec![
                            cell(false, vec![Block::Paragraph(paragraph("Inside", None))]),
                            cell(true, vec![]),
                        ],
                    }],
                }),
            ],
        }));
        same(&Content::Word(Word::default()));
    }

    #[test]
    fn a_presentation_is_read_as_the_wire_has_it() {
        let shape = |kind, text| Shape {
            id: 0,
            name: "Title 1".into(),
            kind,
            placeholder: Some("ctrTitle".into()),
            geometry: None,
            inherited: false,
            grouped: false,
            fill: None,
            shade: None,
            image: None,
            line: Line::default(),
            text,
            paragraphs: vec![SlideParagraph {
                text: "Winter".into(),
                locked: vec![],
                runs: runs(),
                align: None,
                level: 1,
                list: Some(ListKind::Number),
            }],
        };
        let kinds = [
            ShapeKind::Shape,
            ShapeKind::Picture,
            ShapeKind::Connector,
            ShapeKind::Table,
            ShapeKind::Frame,
            ShapeKind::Group,
        ];
        let places = [Some(0), None, Some(7), None, None, None];
        let shapes = kinds.into_iter().zip(places);
        same(&Content::Deck(Deck {
            slides: vec![Slide {
                hidden: true,
                layout: None,
                notes: false,
                background: None,
                shapes: shapes.map(|(kind, text)| shape(kind, text)).collect(),
            }],
            ..Deck::default()
        }));
    }

    #[test]
    fn a_table_is_read_as_the_wire_has_it() {
        let cell = |at: &str, holds, result| Cell {
            at: at.into(),
            holds,
            result,
            format: 1,
        };
        let known = |value, differs| Some(CellResult::Known { value, differs });
        let unknown = Some(CellResult::Unknown {
            why: "It asks the network.".into(),
        });
        same(&Content::Workbook(Workbook {
            sheets: vec![Sheet {
                name: "Costs".into(),
                hidden: true,
                cells: true,
                columns: vec![],
                rows: vec![],
                merged: vec![],
                frozen: (0, 0),
            }],
            formats: vec![
                CellFormat::default(),
                CellFormat {
                    number: Some("yyyy-mm-dd".into()),
                    bold: Some(true),
                    strike: Some(false),
                    ..CellFormat::default()
                },
            ],
            cells: vec![Cells {
                sheet: 0,
                cells: vec![
                    cell("A1", CellContent::Empty, None),
                    cell("B1", CellContent::Number(-0.1), None),
                    cell("C1", CellContent::Number(46_000.0), None),
                    cell("D1", CellContent::Text("Tar".into()), None),
                    cell("E1", CellContent::Bool(true), None),
                    cell("F1", CellContent::Bool(false), None),
                    cell("G1", CellContent::Error("#N/A".into()), None),
                    cell("H1", CellContent::Unreadable, None),
                    cell(
                        "I1",
                        CellContent::Formula("B1*2".into()),
                        known(CellContent::Number(-0.2), vec!["Rounds.".into()]),
                    ),
                    cell("J1", CellContent::Formula("WEB()".into()), unknown),
                ],
                parted: vec![],
            }],
            lines: vec![],
            from_1904: true,
        }));
        same(&Content::Grid(Grid {
            rows: vec![vec!["a".into(), String::new()], vec![]],
        }));
        same(&Content::Text(Text {
            kind: TextKind::default(),
            text: vec!["one".into(), "two\n".into()],
        }));
    }

    #[test]
    fn what_only_an_editor_needs_stays_empty() {
        let locked = vec![Locked {
            start: 0,
            end: 1,
            reason: "A field".into(),
        }];
        let own = Paragraph {
            locked,
            ..paragraph("Field", None)
        };
        let word = |own| {
            Content::Word(Word {
                styles: vec![],
                blocks: vec![Block::Paragraph(own)],
            })
        };
        let answer = serde_json::to_value(word(own)).unwrap();
        assert_eq!(content(&answer), Some(word(paragraph("Field", None))));
        let mut deck = json!({"kind": "deck", "holds": {"slides": [{"shapes": [{"name": "A"}]}]}});
        let before = content(&deck);
        deck["holds"]["slides"][0]["shapes"][0]["geometry"] =
            serde_json::to_value(Geometry::default()).unwrap();
        assert_eq!(content(&deck), before);
    }

    #[test]
    fn an_answer_that_is_something_else_is_nothing() {
        let pdf = serde_json::to_value(Content::Pdf(Pdf::default())).unwrap();
        for odd in [pdf, json!({}), json!(null), json!({"kind": "song"})] {
            assert_eq!(content(&odd), None, "{odd}");
        }
    }
}
