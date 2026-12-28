//! Reads the form of a workbook. What the cells hold is in the
//! [`Outline`](crate::Outline), where each names its format here by number.

use crate::{
    Refusal,
    parts::Parts,
    sheet::{address::Rect, book::Book, calc::from_1904},
    xml::{Ns, Xml},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Horizontal {
    /// Text to the left, numbers to the right.
    General,
    Left,
    Center,
    Right,
}

/// None says nothing about a property.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CellFormat {
    /// A number format as Excel writes it, such as `0.00` or `yyyy-mm-dd`.
    pub number: Option<String>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    /// In points.
    pub size: Option<f64>,
    /// Six hexadecimal digits, red first. A colour from the theme isn't told.
    pub color: Option<String>,
    pub font: Option<String>,
    /// As `color`; "" is no fill.
    pub fill: Option<String>,
    pub align: Option<Horizontal>,
    pub wrap: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ColumnModel {
    /// Counting from one.
    pub first: u32,
    pub last: u32,
    pub width: Option<f64>,
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RowModel {
    pub row: u32,
    pub height: Option<f64>,
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SheetModel {
    pub name: String,
    pub hidden: bool,
    /// False for a chart sheet and the like.
    pub cells: bool,
    /// Columns and rows that say something of themselves.
    pub columns: Vec<ColumnModel>,
    pub rows: Vec<RowModel>,
    pub merged: Vec<String>,
    /// Rows and columns that stay in sight.
    pub frozen: (u32, u32),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BookModel {
    pub sheets: Vec<SheetModel>,
    /// By the number a cell's `style` gives.
    pub formats: Vec<CellFormat>,
    /// Days are counted from 1 January 1904.
    pub from_1904: bool,
}

pub(crate) fn number<T: std::str::FromStr>(xml: &Xml, node: usize, name: &str) -> Option<T> {
    xml.attribute(node, name)?.trim().parse().ok()
}

/// A size, which has to be a number that equals itself.
fn size(xml: &Xml, node: usize, name: &str) -> Option<f64> {
    number(xml, node, name).filter(|n: &f64| n.is_finite())
}

pub(crate) fn yes(xml: &Xml, node: usize, name: &str) -> bool {
    matches!(xml.attribute(node, name), Some("1" | "true"))
}

/// The children of a list under the root.
pub(crate) fn listed(xml: &Xml, list: &str, item: &'static str) -> Vec<usize> {
    let list = xml.child(0, Ns::Sheet, list);
    let items = list.into_iter().flat_map(|l| xml.children(l));
    items.filter(|&n| xml.is(n, Ns::Sheet, item)).collect()
}

/// Formats every program knows by number.
pub(crate) const BUILT_IN: [(u32, &str); 11] = [
    (0, "General"),
    (1, "0"),
    (2, "0.00"),
    (3, "#,##0"),
    (4, "#,##0.00"),
    (9, "0%"),
    (10, "0.00%"),
    (11, "0.00E+00"),
    (12, "# ?/?"),
    (13, "# ??/??"),
    (49, "@"),
];

/// More that are known by number. They are only read: whoever asks for such a format gets it as
/// it is written. For the dates 14 and 22 each system has an order of its own, so these have the
/// one that nobody can misread. A currency (5 to 8, 42 and 44) is that of the system, which a
/// file doesn't say, so those stay bare numbers.
const READ: [(u32, &str); 18] = [
    (14, "yyyy-mm-dd"),
    (15, "d-mmm-yy"),
    (16, "d-mmm"),
    (17, "mmm-yy"),
    (18, "h:mm AM/PM"),
    (19, "h:mm:ss AM/PM"),
    (20, "h:mm"),
    (21, "h:mm:ss"),
    (22, "yyyy-mm-dd h:mm"),
    (37, "#,##0_);(#,##0)"),
    (38, "#,##0_);[Red](#,##0)"),
    (39, "#,##0.00_);(#,##0.00)"),
    (40, "#,##0.00_);[Red](#,##0.00)"),
    (41, "_(* #,##0_);_(* (#,##0);_(* \"-\"_);_(@_)"),
    (43, "_(* #,##0.00_);_(* (#,##0.00);_(* \"-\"??_);_(@_)"),
    (45, "mm:ss"),
    (46, "[h]:mm:ss"),
    (47, "mm:ss.0"),
];

/// What the `cellXfs` of the styles part look like.
pub(crate) fn formats(xml: &Xml) -> Vec<CellFormat> {
    let fonts = listed(xml, "fonts", "font");
    let fills = listed(xml, "fills", "fill");
    let numbers = listed(xml, "numFmts", "numFmt");
    let each = listed(xml, "cellXfs", "xf").into_iter();
    each.map(|xf| {
        // One that names no font has the first.
        let font = number::<usize>(xml, xf, "fontId").unwrap_or(0);
        let font = fonts.get(font);
        let fill = number::<usize>(xml, xf, "fillId").and_then(|n| fills.get(n));
        let code = number::<u32>(xml, xf, "numFmtId").unwrap_or(0);
        let mut format = font.map_or_else(CellFormat::default, |&f| fonted(xml, f));
        format.number = numbers
            .iter()
            .filter(|&&n| number(xml, n, "numFmtId") == Some(code))
            .find_map(|&n| xml.attribute(n, "formatCode").map(str::to_owned))
            .or_else(|| {
                let known = BUILT_IN.iter().chain(&READ).find(|b| b.0 == code);
                known.map(|b| b.1.to_owned())
            });
        format.fill = fill.and_then(|&f| filled(xml, f));
        if let Some(alignment) = xml.child(xf, Ns::Sheet, "alignment") {
            format.align = match xml.attribute(alignment, "horizontal") {
                Some("general") => Some(Horizontal::General),
                Some("left") => Some(Horizontal::Left),
                Some("center") => Some(Horizontal::Center),
                Some("right") => Some(Horizontal::Right),
                _ => None,
            };
            let wrap = xml.attribute(alignment, "wrapText");
            format.wrap = wrap.map(|_| yes(xml, alignment, "wrapText"));
        }
        format
    })
    .collect()
}

fn rgb(xml: &Xml, holder: usize, name: &str) -> Option<String> {
    let color = xml.child(holder, Ns::Sheet, name)?;
    let value = xml.attribute(color, "rgb")?;
    // The first pair is how solid it is, which Excel ignores.
    let plain = value.len() == 8 && value.is_ascii() && xml.attribute(color, "tint").is_none();
    plain.then(|| value[2..].to_ascii_uppercase())
}

fn fonted(xml: &Xml, font: usize) -> CellFormat {
    let on = |name: &str| {
        let node = xml.child(font, Ns::Sheet, name)?;
        Some(!matches!(
            xml.attribute(node, "val"),
            Some("0" | "false" | "none")
        ))
    };
    let value = |name: &str| {
        let node = xml.child(font, Ns::Sheet, name)?;
        xml.attribute(node, "val")
    };
    CellFormat {
        bold: on("b"),
        italic: on("i"),
        underline: on("u"),
        strike: on("strike"),
        size: xml
            .child(font, Ns::Sheet, "sz")
            .and_then(|n| size(xml, n, "val")),
        color: rgb(xml, font, "color"),
        font: value("name").map(str::to_owned),
        ..CellFormat::default()
    }
}

fn filled(xml: &Xml, fill: usize) -> Option<String> {
    let pattern = xml.child(fill, Ns::Sheet, "patternFill")?;
    match xml.attribute(pattern, "patternType") {
        None | Some("none") => Some(String::new()),
        Some("solid") => rgb(xml, pattern, "fgColor"),
        _ => None,
    }
}

/// The columns as the sheet lists them. Two side by side may say the same.
pub(crate) fn stretches(xml: &Xml) -> Vec<ColumnModel> {
    let all = listed(xml, "cols", "col").into_iter();
    let all = all.filter_map(|n| {
        let own = yes(xml, n, "customWidth");
        Some(ColumnModel {
            first: number(xml, n, "min")?,
            last: number(xml, n, "max")?,
            width: size(xml, n, "width").filter(|_| own),
            hidden: yes(xml, n, "hidden"),
        })
    });
    all.collect()
}

/// Columns side by side that say the same are told as one.
pub(crate) fn joined(all: impl Iterator<Item = ColumnModel>) -> Vec<ColumnModel> {
    let mut found: Vec<ColumnModel> = Vec::new();
    for column in all.filter(|c| c.width.is_some() || c.hidden) {
        let like = |last: &&mut ColumnModel| {
            last.last.checked_add(1) == Some(column.first)
                && (last.width, last.hidden) == (column.width, column.hidden)
        };
        match found.last_mut().filter(like) {
            Some(last) => last.last = column.last,
            None => found.push(column),
        }
    }
    found
}

fn rows(xml: &Xml) -> Vec<RowModel> {
    let mut last: u32 = 0;
    let all = listed(xml, "sheetData", "row").into_iter();
    let all = all.map(|n| {
        last = number(xml, n, "r").unwrap_or(last.saturating_add(1));
        RowModel {
            row: last,
            height: size(xml, n, "ht").filter(|_| yes(xml, n, "customHeight")),
            hidden: yes(xml, n, "hidden"),
        }
    });
    all.filter(|r| r.height.is_some() || r.hidden).collect()
}

fn frozen(xml: &Xml) -> (u32, u32) {
    let view = listed(xml, "sheetViews", "sheetView").first().copied();
    let pane = view.and_then(|v| xml.child(v, Ns::Sheet, "pane"));
    let state = pane.and_then(|p| xml.attribute(p, "state"));
    let Some(pane) = pane.filter(|_| matches!(state, Some("frozen" | "frozenSplit"))) else {
        return (0, 0);
    };
    let split = |name| number::<f64>(xml, pane, name).unwrap_or(0.0) as u32;
    (split("ySplit"), split("xSplit"))
}

pub(crate) fn sheet(xml: &Xml, name: &str, hidden: bool) -> SheetModel {
    let merged = listed(xml, "mergeCells", "mergeCell").into_iter();
    let merged = merged.filter_map(|n| Rect::parse(xml.attribute(n, "ref")?));
    SheetModel {
        name: name.to_owned(),
        hidden,
        cells: true,
        columns: joined(stretches(xml).into_iter()),
        rows: rows(xml),
        merged: merged.map(|r| r.name()).collect(),
        frozen: frozen(xml),
    }
}

/// The workbook part's entries for its sheets, in order.
pub(crate) fn entries(xml: &Xml) -> Vec<usize> {
    listed(xml, "sheets", "sheet")
}

pub(crate) fn read(parts: &Parts, main: usize) -> Result<BookModel, Refusal> {
    let book = Book::load(parts, main)?;
    let source = parts.text(main)?;
    let xml = Xml::parse(&source, parts)?;
    let mut sheets = Vec::new();
    for (entry, own) in entries(&xml).into_iter().zip(&book.sheets) {
        let state = xml.attribute(entry, "state");
        let hidden = matches!(state, Some("hidden" | "veryHidden"));
        sheets.push(match &own.part {
            Some((_, text)) => sheet(&Xml::parse(text, parts)?, &own.name, hidden),
            None => SheetModel {
                name: own.name.clone(),
                hidden,
                cells: false,
                columns: Vec::new(),
                rows: Vec::new(),
                merged: Vec::new(),
                frozen: (0, 0),
            },
        });
    }
    let formats = match parts.linked(&parts.name(main), "styles")? {
        Some(part) => {
            let source = parts.text(part)?;
            formats(&Xml::parse(&source, parts)?)
        }
        None => Vec::new(),
    };
    Ok(BookModel {
        sheets,
        formats,
        from_1904: from_1904(parts, main)?,
    })
}
