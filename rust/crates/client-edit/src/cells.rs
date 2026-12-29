//! What can be done with several cells of a workbook at once: number formats, colours, sizes,
//! widths and heights, and showing them as one. What stands out as chosen is how the first of
//! them looks, and a change is for all.

use aulora_api::documents::{CellContent, CellFormat, Content, Edits, SheetEdit};

use crate::{
    canvas::{COLORS, Look},
    grid::{Area, Layout, WIDEST},
    look::{Table, name_of},
    numbers::{self, decimals},
    structure::Offer,
};

/// The most cells that get a format at once. The server takes no more.
const MOST: usize = 100_000;
/// One edit has a hundred steps, and the last one of these makes one cell of all.
const EMPTIED: usize = 99;
/// How a number that says nothing of itself is shown.
const AUTOMATIC: &str = "General";
/// So much wider or higher is a line with one press.
const STEP: f64 = 1.25;
/// In points. Excel takes no more.
const HEIGHTS: (f64, f64) = (4., 409.);

/// For the ID of a button, what it says, and the format as Excel writes it.
const NUMBERS: [(&str, &str, &str); 13] = [
    ("automatic", "Automatic", AUTOMATIC),
    ("whole", "1,235", "#,##0"),
    ("decimals", "1,234.50", "#,##0.00"),
    ("percent", "12%", "0%"),
    ("euro", "1,234.50 €", "#,##0.00 \"€\""),
    ("dollar", "$1,234.50", "\"$\"#,##0.00"),
    ("pound", "£1,234.50", "\"£\"#,##0.00"),
    ("date", "2026-05-31", "yyyy-mm-dd"),
    ("date.day", "31.05.2026", "dd.mm.yyyy"),
    ("date.month", "05/31/2026", "mm/dd/yyyy"),
    ("time", "14:30", "hh:mm"),
    ("moment", "2026-05-31 14:30", "yyyy-mm-dd hh:mm"),
    ("text", "Text", "@"),
];
/// In points.
pub(crate) const SIZES: [u32; 9] = [8, 10, 11, 12, 14, 18, 24, 36, 48];

/// The cells that somebody has chosen on a sheet.
pub struct Chosen<'a> {
    pub content: &'a Content,
    pub table: &'a Table,
    pub layout: &'a Layout,
    /// The one that they began with.
    pub at: (usize, usize),
    /// All of them, with whole ones where some are shown as one.
    pub area: Area,
}

/// Showing cells as one.
#[derive(Clone, Debug, PartialEq)]
pub enum Join {
    /// Nothing goes by it.
    Now(Edits),
    /// So many others hold something, which goes. Ask before.
    Empties(usize, Edits),
    No(&'static str),
}

impl Chosen<'_> {
    /// A CSV file has nothing of all this.
    pub fn is_book(&self) -> bool {
        matches!(self.content, Content::Workbook(_))
    }

    /// Why they can't get a format.
    pub fn too_many(&self) -> Option<&'static str> {
        (self.area.count() > MOST)
            .then_some("These are too many cells. 100,000 can be changed at once.")
    }

    fn own(&self) -> CellFormat {
        let cell = self.table.get(self.at.0, self.at.1);
        let format = cell.and_then(|cell| cell.format.clone());
        format.map(|own| (*own).clone()).unwrap_or_default()
    }

    fn form(&self, format: CellFormat) -> Edits {
        Edits::Workbook(vec![SheetEdit::FormatCells {
            sheet: self.table.name.clone(),
            range: self.area.name(),
            format,
        }])
    }

    fn numbered(&self, number: String) -> Edits {
        self.form(CellFormat {
            number: Some(number),
            ..CellFormat::default()
        })
    }

    /// How a number in them can be shown.
    pub fn numbers(&self) -> Vec<Look> {
        if !self.is_book() {
            return vec![];
        }
        let own = self.own().number.unwrap_or_else(|| AUTOMATIC.to_owned());
        // Each says itself what it looks like, as people write it there.
        let words = |words: &str, format: &str| {
            let one = if format.contains('%') { 0.12 } else { 1234.5 };
            let shown = numbers::number(one, format, self.table.region());
            shown.unwrap_or_else(|| words.to_owned())
        };
        let known = NUMBERS.iter().map(|(key, own_words, number)| Look {
            key: format!("number.{key}"),
            words: words(own_words, number),
            on: own.eq_ignore_ascii_case(number),
            color: None,
            edits: self.numbered((*number).to_owned()),
        });
        let digits = [
            ("number.more", "One more decimal", true),
            ("number.fewer", "One decimal fewer", false),
        ];
        let digits = digits.into_iter().filter_map(|(key, words, more)| {
            Some(Look {
                key: key.to_owned(),
                words: words.to_owned(),
                on: false,
                color: None,
                edits: self.numbered(decimals(&own, more)?),
            })
        });
        known.chain(digits).collect()
    }

    /// Colours for what is in them.
    pub fn inks(&self) -> Vec<Look> {
        if !self.is_book() {
            return vec![];
        }
        let own = self.own().color;
        let all = COLORS.iter().filter_map(|(name, color)| {
            let color = (*color)?;
            let low = name.to_lowercase();
            Some(Look {
                key: format!("ink.{low}"),
                words: format!("Text: {low}"),
                on: own
                    .as_ref()
                    .is_some_and(|own| own.eq_ignore_ascii_case(color)),
                color: Some(color),
                edits: self.form(CellFormat {
                    color: Some(color.to_owned()),
                    ..CellFormat::default()
                }),
            })
        });
        all.collect()
    }

    /// Colours behind it. The first is none.
    pub fn fills(&self) -> Vec<Look> {
        if !self.is_book() {
            return vec![];
        }
        // A colour of the workbook's theme isn't told, so nothing is claimed about it.
        let own = self.own().fill;
        let all = COLORS.iter().map(|(name, color)| {
            let low = name.to_lowercase();
            let color = color.unwrap_or_default();
            Look {
                key: format!("fill.{low}"),
                words: format!("Fill: {low}"),
                on: own
                    .as_ref()
                    .is_some_and(|own| own.eq_ignore_ascii_case(color)),
                color: Some(color).filter(|color| !color.is_empty()),
                edits: self.form(CellFormat {
                    fill: Some(color.to_owned()),
                    ..CellFormat::default()
                }),
            }
        });
        all.collect()
    }

    /// How large the letters are.
    pub fn sizes(&self) -> Vec<Look> {
        if !self.is_book() {
            return vec![];
        }
        let own = self.own().size;
        let all = SIZES.iter().map(|&size| Look {
            key: format!("size.{size}"),
            words: size.to_string(),
            on: own == Some(f64::from(size)),
            color: None,
            edits: self.form(CellFormat {
                size: Some(f64::from(size)),
                ..CellFormat::default()
            }),
        });
        all.collect()
    }

    /// How wide their columns are, and how high their rows.
    pub fn lines(&self) -> Vec<Look> {
        if !self.is_book() {
            return vec![];
        }
        let look = |key: &str, words: &str, edit| Look {
            key: key.to_owned(),
            words: words.to_owned(),
            on: false,
            color: None,
            edits: Edits::Workbook(vec![edit]),
        };
        // To one decimal, and nothing if it doesn't go any farther.
        let step = |from: f64, by: f64, (least, most): (f64, f64)| {
            let to = ((from * by).clamp(least, most) * 10.).round() / 10.;
            ((to - from).abs() > 0.05).then_some(to)
        };
        let wide = |width| SheetEdit::SetColumnWidth {
            sheet: self.table.name.clone(),
            columns: self.area.columns_name(),
            width,
        };
        let high = |height| SheetEdit::SetRowHeight {
            sheet: self.table.name.clone(),
            rows: self.area.rows_name(),
            height,
        };
        let (width, height) = (self.layout.width(self.at.1), self.layout.height(self.at.0));
        let widths = (1., WIDEST);
        [
            step(width, 1. / STEP, widths)
                .map(|to| look("narrower", "Narrower columns", wide(Some(to)))),
            step(width, STEP, widths).map(|to| look("wider", "Wider columns", wide(Some(to)))),
            Some(look("usual-width", "Usual width", wide(None))),
            step(height, 1. / STEP, HEIGHTS).map(|to| look("lower", "Lower rows", high(Some(to)))),
            step(height, STEP, HEIGHTS).map(|to| look("higher", "Higher rows", high(Some(to)))),
            Some(look("usual-height", "Usual height", high(None))),
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    fn is_joined(&self) -> bool {
        self.layout.merged.iter().any(|own| own.meets(&self.area))
    }

    /// Whether they can be shown as one. Those that are already have to be split first.
    pub fn can_join(&self) -> bool {
        self.is_book() && self.area.count() > 1 && !self.is_joined()
    }

    pub fn join(&self) -> Join {
        if let Some(why) = self.too_many() {
            return Join::No(why);
        }
        let first = self.area.first();
        let others = self.table.held_in(&self.area).into_iter();
        let others: Vec<_> = others.filter(|(place, _)| *place != first).collect();
        if others.iter().any(|(_, cell)| cell.locked) {
            return Join::No(
                "One of these cells holds a formula that can’t be read here, and it would go.",
            );
        }
        if others.len() > EMPTIED {
            return Join::No(
                "Only the first of these cells is kept, and more than 99 others hold something. Empty them first.",
            );
        }
        let count = others.len();
        let emptied = others
            .into_iter()
            .map(|((row, column), cell)| SheetEdit::Set {
                sheet: self.table.name.clone(),
                cell: name_of(row, column),
                seen: cell.holds.clone().unwrap_or(CellContent::Empty),
                content: CellContent::Empty,
                number: None,
            });
        let join = SheetEdit::MergeCells {
            sheet: self.table.name.clone(),
            range: self.area.name(),
        };
        let edits = Edits::Workbook(emptied.chain([join]).collect());
        match count {
            0 => Join::Now(edits),
            _ => Join::Empties(count, edits),
        }
    }

    /// Each of them by itself again. What they show stays in the first.
    pub fn split(&self) -> Option<Offer> {
        (self.is_book() && self.is_joined()).then(|| Offer {
            key: "split",
            words: "Split the cells",
            edits: Edits::Workbook(vec![SheetEdit::UnmergeCells {
                sheet: self.table.name.clone(),
                range: self.area.name(),
            }]),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::tables;
    use crate::region::Region;
    use aulora_api::documents::{Cell, Cells, Sheet, Workbook};

    fn book(merged: &[&str]) -> Content {
        let cell = |at: &str, holds, format| Cell {
            at: at.into(),
            holds,
            result: None,
            format,
        };
        let text = |own: &str| CellContent::Text(own.into());
        Content::Workbook(Workbook {
            sheets: vec![Sheet {
                name: "Costs".into(),
                hidden: false,
                cells: true,
                columns: vec![],
                rows: vec![],
                merged: merged.iter().map(|&name| name.into()).collect(),
                frozen: (0, 0),
            }],
            formats: vec![
                CellFormat::default(),
                CellFormat {
                    number: Some("#,##0.00".into()),
                    size: Some(24.),
                    fill: Some("D93025".into()),
                    ..CellFormat::default()
                },
            ],
            cells: vec![Cells {
                sheet: 0,
                cells: vec![
                    cell("A1", CellContent::Number(1234.5), 1),
                    cell("B1", text("x"), 0),
                    cell("A2", text("y"), 0),
                    cell("B2", CellContent::Empty, 1),
                    cell("C3", CellContent::Unreadable, 0),
                ],
                parted: vec![],
            }],
            ..Workbook::default()
        })
    }

    /// What `act` says of the cells from `at` to `far`.
    fn with<T>(
        content: &Content,
        at: (usize, usize),
        far: (usize, usize),
        act: impl Fn(&Chosen) -> T,
    ) -> T {
        let table = tables(content, Region::default()).remove(0);
        let layout = Layout::named(content, "Costs");
        let area = layout.between(at, far);
        act(&Chosen {
            content,
            table: &table,
            layout: &layout,
            at,
            area,
        })
    }

    fn step(edits: &Edits) -> &SheetEdit {
        let Edits::Workbook(steps) = edits else {
            unreachable!()
        };
        &steps[0]
    }

    fn on(looks: &[Look]) -> Vec<&str> {
        let on = looks.iter().filter(|look| look.on);
        on.map(|look| look.key.as_str()).collect()
    }

    #[test]
    fn formats_are_for_all_that_is_chosen_and_said_of_the_first() {
        let content = book(&[]);
        with(&content, (0, 0), (1, 1), |all| {
            let numbers = all.numbers();
            assert_eq!(on(&numbers), ["number.decimals"]);
            let find = |key: &str| numbers.iter().find(|look| look.key == key).unwrap();
            for (key, wanted) in [
                ("number.percent", "0%"),
                ("number.more", "#,##0.000"),
                ("number.fewer", "#,##0.0"),
            ] {
                let SheetEdit::FormatCells { range, format, .. } = step(&find(key).edits) else {
                    unreachable!()
                };
                assert_eq!(range, "A1:B2");
                assert_eq!(format.number.as_deref(), Some(wanted), "{key}");
            }
            assert_eq!(on(&all.sizes()), ["size.24"]);
            assert_eq!(on(&all.fills()), ["fill.red"]);
            assert!(on(&all.inks()).is_empty());
        });
        // Nothing is claimed of a cell that says nothing.
        with(&content, (0, 1), (0, 1), |all| {
            assert_eq!(on(&all.numbers()), ["number.automatic"]);
            assert!(on(&all.fills()).is_empty());
        });
    }

    #[test]
    fn lines_grow_from_what_is_on_screen() {
        with(&book(&[]), (0, 0), (1, 1), |all| {
            let lines = all.lines();
            let find = |key: &str| lines.iter().find(|look| look.key == key).unwrap();
            let SheetEdit::SetColumnWidth { columns, width, .. } = step(&find("wider").edits)
            else {
                unreachable!()
            };
            assert_eq!((columns.as_str(), *width), ("A:B", Some(16.3)));
            // The first row is as high as its letters of 24 points need it.
            let SheetEdit::SetRowHeight { rows, height, .. } = step(&find("higher").edits) else {
                unreachable!()
            };
            assert_eq!((rows.as_str(), *height), ("1:2", Some(40.9)));
        });
    }

    #[test]
    fn nothing_goes_unasked_when_cells_become_one() {
        let content = book(&[]);
        let empty = |cell: &str, seen: &str| SheetEdit::Set {
            sheet: "Costs".into(),
            cell: cell.into(),
            seen: CellContent::Text(seen.into()),
            content: CellContent::Empty,
            number: None,
        };
        let one = |range: &str| SheetEdit::MergeCells {
            sheet: "Costs".into(),
            range: range.into(),
        };
        let joined = with(&content, (0, 0), (1, 1), |all| all.join());
        let steps = vec![empty("B1", "x"), empty("A2", "y"), one("A1:B2")];
        assert_eq!(joined, Join::Empties(2, Edits::Workbook(steps)));
        // Empty cells ask nothing, whichever corner somebody began with.
        let joined = with(&content, (5, 4), (4, 3), |all| all.join());
        assert_eq!(joined, Join::Now(Edits::Workbook(vec![one("D5:E6")])));
        // Nobody could say what goes there.
        let joined = with(&content, (1, 1), (2, 2), |all| all.join());
        assert!(matches!(joined, Join::No(_)));
        assert!(!with(&content, (0, 0), (0, 0), |all| all.can_join()));
        assert!(with(&content, (0, 0), (0, 0), |all| all.split()).is_none());
        // What is one already is taken as a whole, and can be split.
        let content = book(&["B2:C3"]);
        assert!(!with(&content, (0, 0), (1, 1), |all| all.can_join()));
        let offer = with(&content, (0, 0), (1, 1), |all| all.split()).unwrap();
        let SheetEdit::UnmergeCells { range, .. } = step(&offer.edits) else {
            unreachable!()
        };
        assert_eq!(range, "A1:C3");
    }

    #[test]
    fn a_table_of_text_has_no_formats() {
        let content = Content::Grid(aulora_api::documents::Grid {
            rows: vec![vec!["a".into(), "b".into()]],
        });
        with(&content, (0, 0), (0, 1), |all| {
            assert!(all.numbers().is_empty() && all.lines().is_empty());
            assert!(!all.can_join() && all.split().is_none());
        });
    }
}
