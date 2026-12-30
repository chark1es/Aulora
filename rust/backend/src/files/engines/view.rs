//! What a file holds, in the wire's words and in parts that a client can show one by one.
use super::super::edit::Refusal;
use super::to_wire;
use aulora_api::{
    documents::{
        self as wire, Cell, CellContent, CellResult, Cells, Content, Deck, Grid, Lined, Pdf,
        Picture, Text, TextKind, Word, Workbook,
    },
    files::Format,
};
use aulora_documents::{
    Calculated, Document, Format as Office, Inherited, Outcome, Outline, Scope,
};
use aulora_plain::{CsvLimits, ImageLimits, TextFile, TextLimits};
use serde::Serialize;
use std::collections::HashMap;

/// About how much JSON a part has. One thing alone can be larger, such as a long table.
const PART: usize = 1024 * 1024;
/// All parts together. They stay in the server's memory for a while.
const MOST: usize = 64 * 1024 * 1024;
const TOO_MUCH: &str =
    "it holds too much to be shown here. Save it to your computer and open it in another app";

pub(super) fn limits() -> aulora_documents::Limits {
    aulora_documents::Limits {
        // The formulas are only shown here, and nobody waits half a minute for that.
        steps: 5_000_000,
        ..aulora_documents::Limits::default()
    }
}

fn odd() -> Refusal {
    Refusal::No("it can't be shown".into())
}

/// The items in order, a part's worth at a time. At least one part, which can be empty.
pub(in crate::files) fn split<T: Serialize>(items: Vec<T>) -> Result<Vec<Vec<T>>, Refusal> {
    let (mut parts, mut size) = (vec![Vec::new()], 0);
    for item in items {
        let more = serde_json::to_vec(&item).map_err(|_| odd())?.len();
        if size > 0 && size + more > PART {
            parts.push(Vec::new());
            size = 0;
        }
        size += more;
        if let Some(part) = parts.last_mut() {
            part.push(item);
        }
    }
    Ok(parts)
}

fn word(bytes: &[u8]) -> Result<Vec<Content>, Refusal> {
    let model = Document::open(Office::Docx, bytes, limits())?.word()?;
    let blocks = model.blocks.iter().map(to_wire);
    let blocks = split(blocks.collect::<Result<Vec<wire::Block>, _>>()?)?;
    let mut styles: Vec<wire::Style> = to_wire(&model.styles)?;
    let each = blocks.into_iter().map(|blocks| {
        Content::Word(Word {
            styles: std::mem::take(&mut styles),
            blocks,
        })
    });
    Ok(each.collect())
}

/// What a formula gives: the result in the file, or else the one worked out here.
fn result(
    cell: &aulora_documents::Cell,
    calculated: Option<&Calculated>,
) -> Result<Option<CellResult>, Refusal> {
    if let Some(cached) = &cell.cached {
        return Ok(Some(CellResult::Known {
            value: to_wire(cached)?,
            differs: Vec::new(),
        }));
    }
    let Some(found) = calculated else {
        return Ok(None);
    };
    Ok(Some(match &found.outcome {
        Outcome::Value(value) => CellResult::Known {
            value: to_wire(value)?,
            differs: found.differs.iter().map(|&rule| rule.to_owned()).collect(),
        },
        Outcome::Unknown(why) => CellResult::Unknown {
            why: (*why).to_owned(),
        },
    }))
}

/// More of them could make a part of any size. Whoever types into a row behind these is told that
/// the cell shows numbers in another way, and nothing is saved wrongly.
const LINES: usize = 10_000;

/// The rows and columns that have a format, those beside each other with the same one as one.
fn lines(inherited: &[Inherited]) -> Vec<Lined> {
    let mut all: Vec<Lined> = Vec::new();
    for (sheet, own) in inherited.iter().enumerate() {
        let rows = own
            .rows
            .iter()
            .map(|(row, style)| (true, *row, *row, *style));
        let columns = own.columns.iter().map(|own| (false, own.0, own.1, own.2));
        for (rows, first, last, format) in rows.chain(columns) {
            let joins = |before: &&mut Lined| {
                (before.sheet, before.rows, before.format) == (sheet, rows, format)
                    && before.last + 1 == first
            };
            match all.last_mut().filter(joins) {
                Some(before) => before.last = last,
                None => all.push(Lined {
                    sheet,
                    rows,
                    first,
                    last,
                    format,
                }),
            }
        }
    }
    all.truncate(LINES);
    all
}

fn workbook(bytes: &[u8]) -> Result<Vec<Content>, Refusal> {
    let document = Document::open(Office::Xlsx, bytes, limits())?;
    let model = document.workbook()?;
    let Outline::Sheets(outline) = document.outline()? else {
        return Err(odd());
    };
    let missing = document.calculate(Scope::Missing)?;
    let missing: HashMap<(&str, &str), &Calculated> = missing
        .iter()
        .map(|found| ((found.sheet.as_str(), found.cell.as_str()), found))
        .collect();
    let parted = document.parted()?;
    let inherited = document.inherited()?;
    let mut all = Vec::new();
    for (index, sheet) in outline.iter().enumerate() {
        for cell in &sheet.cells {
            let place = (sheet.name.as_str(), cell.address.as_str());
            let made = Cell {
                at: cell.address.clone(),
                holds: to_wire(&cell.content)?,
                result: result(cell, missing.get(&place).copied())?,
                format: cell.style,
            };
            let own = parted.get(index);
            let is_parted = own.is_some_and(|own| own.contains(&cell.address));
            all.push((index, made, is_parted));
        }
        // In a row or a column with a format, one without any says something, too.
        let bare = inherited.get(index).into_iter();
        for at in bare.flat_map(Inherited::bare_names) {
            let made = Cell {
                at,
                holds: CellContent::Empty,
                result: None,
                format: 0,
            };
            all.push((index, made, false));
        }
    }
    let mut lines = lines(&inherited);
    let mut sheets: Vec<wire::Sheet> = to_wire(&model.sheets)?;
    let mut formats: Vec<wire::CellFormat> = to_wire(&model.formats)?;
    let each = split(all)?.into_iter().map(|part| {
        let mut cells: Vec<Cells> = Vec::new();
        for (sheet, cell, is_parted) in part {
            let parted = is_parted.then(|| cell.at.clone());
            match cells.last_mut().filter(|last| last.sheet == sheet) {
                Some(last) => {
                    last.cells.push(cell);
                    last.parted.extend(parted);
                }
                None => cells.push(Cells {
                    sheet,
                    cells: vec![cell],
                    parted: parted.into_iter().collect(),
                }),
            }
        }
        Content::Workbook(Workbook {
            sheets: std::mem::take(&mut sheets),
            formats: std::mem::take(&mut formats),
            cells,
            lines: std::mem::take(&mut lines),
            from_1904: model.from_1904,
        })
    });
    Ok(each.collect())
}

fn deck(bytes: &[u8]) -> Result<Vec<Content>, Refusal> {
    let model = Document::open(Office::Pptx, bytes, limits())?.deck()?;
    let slides = model.slides.iter().map(to_wire);
    let slides = split(slides.collect::<Result<Vec<wire::Slide>, _>>()?)?;
    let mut layouts: Vec<wire::Layout> = to_wire(&model.layouts)?;
    let each = slides.into_iter().map(|slides| {
        Content::Deck(Deck {
            width: model.width,
            height: model.height,
            layouts: std::mem::take(&mut layouts),
            slides,
        })
    });
    Ok(each.collect())
}

/// A copy of a PDF with its highlights and drawings as a part of the pages.
pub(super) fn drawn(bytes: &[u8]) -> Result<Vec<u8>, Refusal> {
    let document = aulora_pdf::Document::open(bytes, aulora_pdf::Limits::default())?;
    let made = document.flatten(aulora_pdf::Flatten::default())?;
    if made.drawn == 0 {
        return Err(Refusal::No(
            "no highlight and no drawing without a note is in it".into(),
        ));
    }
    Ok(made.bytes)
}

fn pdf(bytes: &[u8]) -> Result<Vec<Content>, Refusal> {
    let document = aulora_pdf::Document::open(bytes, aulora_pdf::Limits::default())?;
    let pages = document.pages().iter().map(|page| {
        Ok(wire::Page {
            crop: to_wire(page.crop)?,
            rotate: page.rotate,
            user_unit: page.user_unit,
            annotations: to_wire(document.annotations(page.number)?)?,
        })
    });
    let pages = split(pages.collect::<Result<Vec<_>, Refusal>>()?)?;
    let each = pages.into_iter().map(|pages| Content::Pdf(Pdf { pages }));
    Ok(each.collect())
}

/// One picture of a presentation. It is decoded once here, where nothing can be reached, so that
/// a damaged one doesn't get to anybody's app.
pub(super) fn image(format: Format, part: &str, bytes: &[u8]) -> Result<Vec<u8>, Refusal> {
    if format != Format::Pptx {
        return Err(Refusal::No(
            "files of this kind have no pictures here".into(),
        ));
    }
    let found = Document::open(Office::Pptx, bytes, limits())?.image(part)?;
    let limits = ImageLimits {
        side: 12_000,
        pixels: 40_000_000,
        ..ImageLimits::default()
    };
    aulora_plain::Picture::open(&found, limits)?;
    Ok(found)
}

fn picture(bytes: &[u8]) -> Result<Vec<Content>, Refusal> {
    let model = aulora_plain::Picture::open(bytes, ImageLimits::default())?.model();
    Ok(vec![Content::Picture(Picture {
        width: model.width,
        height: model.height,
        lossy: model.lossy,
    })])
}

/// Pieces of at most a part, none of which splits a character.
fn pieces(text: &str) -> Vec<String> {
    let (mut made, mut rest) = (Vec::new(), text);
    while rest.len() > PART {
        let mut at = PART;
        while !rest.is_char_boundary(at) {
            at -= 1;
        }
        let (piece, after) = rest.split_at(at);
        made.push(piece.to_owned());
        rest = after;
    }
    made.push(rest.to_owned());
    made
}

fn text(kind: TextKind, bytes: &[u8]) -> Result<Vec<Content>, Refusal> {
    let file = TextFile::open(bytes, TextLimits::default())?;
    if kind == TextKind::Csv
        && let Ok(grid) = aulora_plain::Grid::read(file.text(), None, CsvLimits::default())
    {
        let rows = (0..grid.row_count()).filter_map(|row| grid.row(row));
        let rows = rows.map(|row| row.iter().map(|field| field.value.clone()).collect());
        let rows = split(rows.collect::<Vec<Vec<String>>>())?;
        let each = rows.into_iter().map(|rows| Content::Grid(Grid { rows }));
        return Ok(each.collect());
    }
    let each = pieces(file.text()).into_iter().map(|piece| {
        Content::Text(Text {
            kind,
            text: vec![piece],
        })
    });
    Ok(each.collect())
}

pub(super) fn view(format: Format, kind: TextKind, bytes: &[u8]) -> Result<Vec<Vec<u8>>, Refusal> {
    let parts = match format {
        Format::Docx => word(bytes)?,
        Format::Xlsx => workbook(bytes)?,
        Format::Pptx => deck(bytes)?,
        Format::Pdf => pdf(bytes)?,
        Format::Png | Format::Jpeg | Format::Webp => picture(bytes)?,
        Format::Text => text(kind, bytes)?,
        Format::Gif => return Err(Refusal::No("its frames would be lost".into())),
        Format::Film | Format::Sound | Format::Other => {
            return Err(Refusal::No("nothing here reads such a file".into()));
        }
    };
    let (mut made, mut total) = (Vec::with_capacity(parts.len()), 0);
    for part in parts {
        let part = serde_json::to_vec(&part).map_err(|_| odd())?;
        total += part.len();
        if total > MOST {
            return Err(Refusal::No(TOO_MUCH.into()));
        }
        made.push(part);
    }
    Ok(made)
}
