//! What a file holds, for a client to show, and the changes it can ask for. The server
//! reads and writes the files, so every client works with these and knows no format.
//!
//! **A view comes in parts.** Ask for part 0, and then for the others up to
//! [`Viewed::parts`](crate::files::Viewed::parts). Every list goes on in the next part,
//! and everything else is the same in each. [`Content::join`] puts them together.
//!
//! **A change says what was seen** where it is to be made, so that it can't land on
//! something else. Places count from zero. Offsets in Word and PowerPoint count
//! characters, and in text files bytes of its UTF-8.
use serde::{Deserialize, Serialize};

// --- Text that has a look ---

/// `None` says nothing about it, which leaves it to the style.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct TextFormat {
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    /// In half points.
    pub size: Option<u32>,
    /// Six hexadecimal digits, red first.
    pub color: Option<String>,
    pub font: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Align {
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ListKind {
    Bullet,
    Number,
    /// Boxes to tick. Only in Google Docs, which doesn't say which are ticked.
    Check,
}

/// Part of a text that looks one way.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub start: usize,
    pub end: usize,
    pub format: TextFormat,
}

/// Part of a text that leads somewhere.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Link {
    pub start: usize,
    pub end: usize,
    /// An address. For a place in the document itself it begins with `#`, and it is "" if nobody
    /// can say where it leads.
    pub target: String,
}

/// Whether a link may lead there: to a page or to a person. Anything else could start a program.
pub fn is_address(target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    let mut kinds = ["https://", "http://", "mailto:"].into_iter();
    let rest = kinds.find_map(|kind| lower.strip_prefix(kind));
    let odd = |c: char| c.is_control() || c.is_whitespace();
    rest.is_some_and(|rest| !rest.is_empty()) && target.len() <= 2048 && !target.contains(odd)
}

/// Part of a text that can't be typed over, and why. A picture and the like reads as
/// U+FFFC.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Locked {
    pub start: usize,
    pub end: usize,
    pub reason: String,
}

// --- Word ---

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Word {
    pub styles: Vec<Style>,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Style {
    pub id: String,
    pub name: String,
    /// `paragraph`, `character`, `table` or `numbering`.
    pub kind: String,
    pub based_on: Option<String>,
    /// A heading's level, from 1.
    pub heading: Option<u8>,
    pub format: TextFormat,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "block", rename_all = "snake_case")]
pub enum Block {
    Paragraph(Paragraph),
    Table(Table),
    /// Something that can't be edited here.
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ListItem {
    pub kind: ListKind,
    pub level: u8,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Paragraph {
    /// Its place among all of them, those in tables included. Edits name it.
    pub index: usize,
    pub text: String,
    pub locked: Vec<Locked>,
    pub runs: Vec<Run>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<Link>,
    pub style: Option<String>,
    pub align: Option<Align>,
    pub list: Option<ListItem>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Table {
    /// Its place among all of them. Edits name it.
    pub index: usize,
    pub rows: Vec<TableRow>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableRow {
    pub cells: Vec<TableCell>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableCell {
    /// The columns it takes.
    pub span: u32,
    /// It goes on with the cell above and shows nothing itself.
    pub continues: bool,
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "change",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum WordEdit {
    /// Replace `start..end` of a paragraph that read `seen`.
    Type {
        paragraph: usize,
        seen: String,
        start: usize,
        end: usize,
        new: String,
    },
    FormatText {
        paragraph: usize,
        seen: String,
        start: usize,
        end: usize,
        format: TextFormat,
        /// First take away what the text says of itself.
        #[serde(default)]
        clear: bool,
    },
    /// Let part of a text lead to an address that [`is_address`] takes. A link in which that part
    /// is gets the new address as a whole. "" takes away every link that the part touches, also as
    /// a whole.
    Link {
        paragraph: usize,
        seen: String,
        start: usize,
        end: usize,
        target: String,
    },
    /// Set what is stated and leave the rest.
    FormatParagraph {
        paragraph: usize,
        seen: String,
        /// A style's ID, or "" for none.
        #[serde(default)]
        style: Option<String>,
        #[serde(default)]
        align: Option<Align>,
        #[serde(default)]
        list: Option<ListItem>,
        /// Take it out of its list.
        #[serde(default)]
        no_list: bool,
    },
    SplitParagraph {
        paragraph: usize,
        seen: String,
        at: usize,
    },
    /// Put the next paragraph's content at the end of this one.
    JoinParagraphs {
        paragraph: usize,
        seen: String,
    },
    RemoveParagraph {
        paragraph: usize,
        seen: String,
    },
    /// Put an empty table after a paragraph.
    InsertTable {
        paragraph: usize,
        seen: String,
        rows: usize,
        columns: usize,
    },
    /// `seen` is how many rows there were.
    InsertRow {
        table: usize,
        seen: usize,
        row: usize,
    },
    RemoveRow {
        table: usize,
        seen: usize,
        row: usize,
    },
    /// `seen` is how many columns there were.
    InsertColumn {
        table: usize,
        seen: usize,
        column: usize,
    },
    RemoveColumn {
        table: usize,
        seen: usize,
        column: usize,
    },
}

// --- Workbooks ---

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Workbook {
    pub sheets: Vec<Sheet>,
    /// What cells look like. A cell names one by its place here.
    pub formats: Vec<CellFormat>,
    /// Cells that hold something or have a format, sheet by sheet, row by row. A sheet
    /// can come more than once.
    pub cells: Vec<Cells>,
    /// Rows and columns that give a format to cells that aren't in `cells`, first the rows. Whatever
    /// is typed into such a cell gets it, so read a number by it. Where both have one, the row counts.
    /// Of very many, only the first are here.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lines: Vec<Lined>,
    /// Its days are counted from 1 January 1904, as old programs for the Mac did. Otherwise
    /// day 61 is 1 March 1900. Only the format of a cell says that a number is a day.
    pub from_1904: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sheet {
    pub name: String,
    pub hidden: bool,
    /// False for a sheet that is a chart.
    pub cells: bool,
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
    /// Such as `B2:C5`.
    pub merged: Vec<String>,
    /// Rows and columns that stay in sight.
    pub frozen: (u32, u32),
}

/// Rows or columns beside each other with the same format for all their cells, counted from one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lined {
    /// The sheet's place in the workbook.
    pub sheet: usize,
    pub rows: bool,
    pub first: u32,
    pub last: u32,
    /// Its place among the formats.
    pub format: u32,
}

/// Columns that have a width of their own or are hidden, counted from one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Column {
    pub first: u32,
    pub last: u32,
    pub width: Option<f64>,
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub row: u32,
    pub height: Option<f64>,
    pub hidden: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cells {
    /// The sheet's place in the workbook.
    pub sheet: usize,
    pub cells: Vec<Cell>,
    /// Those of them whose text looks one way in one part and another way in the next, such as
    /// `B7`. A change gives all of it one look, so say that before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parted: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cell {
    /// Such as `B7`.
    pub at: String,
    pub holds: CellContent,
    /// Of a formula.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<CellResult>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub format: u32,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // Serde asks for a reference.
fn is_zero(number: &u32) -> bool {
    *number == 0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum CellContent {
    Empty,
    Number(f64),
    Text(String),
    Bool(bool),
    /// Without the `=`.
    Formula(String),
    /// A formula that can't be shown. The cell can't be changed.
    Unreadable,
    /// Such as `#N/A`.
    Error(String),
}

/// A formula without what Google can write in its own way: capitals, and blanks that part
/// nothing. What stands in quotes, such as a text or the name of a sheet, stays as it is.
fn plain(formula: &str) -> String {
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '$');
    let mut made = String::with_capacity(formula.len());
    let (mut quote, mut blank) = (None, false);
    for c in formula.chars() {
        if quote.is_some() {
            made.push(c);
            // One that is doubled closes, and opens again.
            quote = quote.filter(|own| *own != c);
            continue;
        }
        if c.is_whitespace() {
            blank = true;
            continue;
        }
        // Between two areas, a blank means what both have.
        let apart = made.chars().next_back().is_some_and(|last| match last {
            ')' => c == '(' || word(c),
            last => word(last) && word(c),
        });
        if std::mem::take(&mut blank) && apart {
            made.push(' ');
        }
        quote = matches!(c, '"' | '\'').then_some(c);
        made.extend(c.to_uppercase());
    }
    made
}

impl CellContent {
    /// Whether a Google Sheet can give this back as `found` after it was written there. Both the
    /// server and whoever waits for it ask that.
    pub fn arrives_as(&self, found: &Self) -> bool {
        match (self, found) {
            (Self::Formula(a), Self::Formula(b)) => plain(a) == plain(b),
            // An empty text is no text.
            (Self::Text(text), Self::Empty) => text.is_empty(),
            (a, b) => a == b,
        }
    }
}

/// What a formula gives.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum CellResult {
    Known {
        value: CellContent,
        /// Rules of Excel's behind it that LibreOffice doesn't follow. It may show
        /// something else there. Say so with the result.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        differs: Vec<String>,
    },
    /// It can't be told here, and why. The file is fine, and Excel works it out.
    Unknown { why: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Horizontal {
    /// Text to the left, numbers to the right.
    General,
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct CellFormat {
    /// As Excel writes it, such as `0.00` or `yyyy-mm-dd`. A date whose order each system
    /// decides by itself comes with the year first.
    pub number: Option<String>,
    pub bold: Option<bool>,
    pub italic: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
    /// In points.
    pub size: Option<f64>,
    pub color: Option<String>,
    pub font: Option<String>,
    /// As a colour. "" is no fill.
    pub fill: Option<String>,
    pub align: Option<Horizontal>,
    pub wrap: Option<bool>,
}

/// Sheets are named. Ranges, rows and columns are written as in Excel: `B2:C5`, `3:4`,
/// `B:D`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "change",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SheetEdit {
    /// Set a cell that held `seen`.
    Set {
        sheet: String,
        cell: String,
        seen: CellContent,
        content: CellContent,
        /// The format of numbers that the cell had when `content` was read by it, after the steps
        /// before this one, and `General` for none: `20` is something else in a cell for dollars, for
        /// percentages and for days. The change is refused if the cell has another by now. Nothing
        /// where it makes no difference.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        number: Option<String>,
    },
    /// Set what the format states for every cell of a range.
    FormatCells {
        sheet: String,
        range: String,
        format: CellFormat,
    },
    /// `None` goes back to the default.
    SetColumnWidth {
        sheet: String,
        columns: String,
        width: Option<f64>,
    },
    SetRowHeight {
        sheet: String,
        rows: String,
        height: Option<f64>,
    },
    /// As many as `rows` names, in front of its first.
    InsertRows {
        sheet: String,
        rows: String,
    },
    RemoveRows {
        sheet: String,
        rows: String,
    },
    InsertColumns {
        sheet: String,
        columns: String,
    },
    RemoveColumns {
        sheet: String,
        columns: String,
    },
    MergeCells {
        sheet: String,
        range: String,
    },
    UnmergeCells {
        sheet: String,
        range: String,
    },
    AddSheet {
        name: String,
        at: usize,
    },
    RenameSheet {
        sheet: String,
        name: String,
    },
    MoveSheet {
        sheet: String,
        to: usize,
    },
    RemoveSheet {
        sheet: String,
    },
}

// --- Presentations ---

/// Sizes are in EMU, of which an inch has 914,400.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Deck {
    pub width: i64,
    pub height: i64,
    pub layouts: Vec<Layout>,
    pub slides: Vec<Slide>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Layout {
    pub name: String,
}

/// A picture in the file, and what of it is shown.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Image {
    /// Its name, for [`Images::of`](crate::files::Images::of).
    pub part: String,
    /// The same name with the same sum is the same picture, also in another version of the file.
    pub sum: u32,
    /// How much is cut off at the left, the top, the right and the bottom, in 100,000ths of its
    /// size. Less than nothing leaves room there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<[i32; 4]>,
}

/// What is behind the shapes of a slide.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Background {
    /// Of a gradient the first one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image: Option<Image>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Slide {
    pub hidden: bool,
    /// Its place in [`Deck::layouts`].
    pub layout: Option<usize>,
    pub notes: bool,
    /// Its own, or that of its layout or its master. Nothing if nobody knows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<Background>,
    /// From back to front.
    pub shapes: Vec<Shape>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShapeKind {
    Shape,
    Picture,
    Connector,
    Table,
    /// A chart, a diagram or an embedded object.
    Frame,
    Group,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Geometry {
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
    /// Clockwise, in 60,000ths of a degree.
    #[serde(default)]
    pub rotation: i64,
    #[serde(default)]
    pub flip_horizontal: bool,
    #[serde(default)]
    pub flip_vertical: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "paint", rename_all = "snake_case")]
pub enum Paint {
    None,
    Solid { color: String },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Line {
    pub paint: Option<Paint>,
    pub width: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Shape {
    pub id: u32,
    pub name: String,
    pub kind: ShapeKind,
    /// What kind of placeholder it is, such as `title`.
    pub placeholder: Option<String>,
    pub geometry: Option<Geometry>,
    /// The layout says where it is.
    pub inherited: bool,
    pub grouped: bool,
    pub fill: Option<Paint>,
    /// The colour it has by its design, if `fill` can't say it. It is only for showing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shade: Option<String>,
    /// What a picture shows, or a shape that is filled with one. Nothing if it can't be shown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<Image>,
    pub line: Line,
    /// Its place among the shapes with text. Edits of text name it.
    pub text: Option<usize>,
    pub paragraphs: Vec<SlideParagraph>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlideParagraph {
    pub text: String,
    pub locked: Vec<Locked>,
    pub runs: Vec<Run>,
    pub align: Option<Align>,
    pub level: u8,
    pub list: Option<ListKind>,
}

/// Slides are named by their place, shapes by ID, and text by [`Shape::text`] and the
/// paragraph in it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "change",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum SlideEdit {
    Type {
        slide: usize,
        text: usize,
        paragraph: usize,
        seen: String,
        start: usize,
        end: usize,
        new: String,
    },
    /// `seen` is how many slides there were.
    MoveSlide {
        seen: usize,
        from: usize,
        to: usize,
    },
    AddSlide {
        seen: usize,
        at: usize,
        layout: usize,
    },
    DuplicateSlide {
        seen: usize,
        slide: usize,
    },
    RemoveSlide {
        seen: usize,
        slide: usize,
    },
    PlaceShape {
        slide: usize,
        shape: u32,
        /// Where it was.
        seen: Option<Geometry>,
        geometry: Geometry,
    },
    StyleShape {
        slide: usize,
        shape: u32,
        #[serde(default)]
        fill: Option<Paint>,
        #[serde(default)]
        line: Option<Line>,
    },
    FormatText {
        slide: usize,
        text: usize,
        paragraph: usize,
        seen: String,
        start: usize,
        end: usize,
        format: TextFormat,
        #[serde(default)]
        clear: bool,
    },
    FormatParagraph {
        slide: usize,
        text: usize,
        paragraph: usize,
        seen: String,
        #[serde(default)]
        align: Option<Align>,
        #[serde(default)]
        level: Option<u8>,
        #[serde(default)]
        list: Option<ListKind>,
        #[serde(default)]
        no_list: bool,
    },
    SplitParagraph {
        slide: usize,
        text: usize,
        paragraph: usize,
        seen: String,
        at: usize,
    },
    JoinParagraphs {
        slide: usize,
        text: usize,
        paragraph: usize,
        seen: String,
    },
}

// --- PDF ---

/// Pages and what is on them already. The pages are drawn from the file's bytes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Pdf {
    pub pages: Vec<Page>,
}

/// Its space is the file's own: the origin is at the bottom left, and a unit is
/// `user_unit` points.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    /// The part that is shown.
    pub crop: Rect,
    /// Clockwise: 0, 90, 180 or 270.
    pub rotate: u16,
    pub user_unit: f64,
    pub annotations: Vec<Annotation>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rect {
    pub left: f64,
    pub bottom: f64,
    pub right: f64,
    pub top: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Annotation {
    /// Such as `Highlight`, `Ink` or `Text`.
    pub kind: String,
    pub rect: Option<Rect>,
    pub author: Option<String>,
    pub text: Option<String>,
    pub name: Option<String>,
    pub hidden: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

/// One marked piece of a line, named as its text reads.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Quad {
    pub top_left: Point,
    pub top_right: Point,
    pub bottom_left: Point,
    pub bottom_right: Point,
}

/// Something to add to a page, or to take off it again. The server adds who and when. `name` is the client's: 1
/// to 128 letters and digits that nothing else on the page has. Colours are red, green
/// and blue from 0 to 1.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Mark {
    Highlight {
        page: usize,
        quads: Vec<Quad>,
        color: [f64; 3],
        opacity: f64,
        #[serde(default)]
        note: Option<String>,
        name: String,
    },
    Ink {
        page: usize,
        strokes: Vec<Vec<Point>>,
        width: f64,
        color: [f64; 3],
        opacity: f64,
        #[serde(default)]
        note: Option<String>,
        name: String,
    },
    Comment {
        page: usize,
        at: Point,
        text: String,
        color: [f64; 3],
        name: String,
    },
    /// Takes off a mark that the file has already, whoever made it. `name` and `text` are those
    /// of its [`Annotation`]. If it is gone or says something else by now, nothing is saved. The
    /// file's earlier versions keep it.
    Remove {
        page: usize,
        name: String,
        #[serde(default)]
        text: Option<String>,
    },
}

// --- Pictures and text ---

/// The picture itself is the file's bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Picture {
    /// As shown, in pixels.
    pub width: u32,
    pub height: u32,
    /// Saving costs a little quality. Say so before.
    pub lossy: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case", deny_unknown_fields)]
pub enum PictureEdit {
    RotateRight,
    RotateLeft,
    /// Keep this part, in pixels as shown.
    Crop {
        left: u32,
        top: u32,
        width: u32,
        height: u32,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextKind {
    #[default]
    Text,
    Markdown,
    Csv,
    Code,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Text {
    /// By the file's name.
    pub kind: TextKind,
    /// In pieces, to be put together as they are.
    pub text: Vec<String>,
}

/// Replace `start..end`, which read `seen`. A line break takes the form of those around it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TextEdit {
    pub start: usize,
    pub end: usize,
    pub seen: String,
    pub new: String,
}

/// A CSV file. One whose quotes don't match comes as [`Text`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Grid {
    /// Nothing in it is worked out: `=1+1` is text. Rows can differ in length.
    pub rows: Vec<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case", deny_unknown_fields)]
pub enum GridEdit {
    Set {
        row: usize,
        column: usize,
        seen: String,
        value: String,
    },
    InsertRow {
        row: usize,
        values: Vec<String>,
    },
    RemoveRow {
        row: usize,
    },
    InsertColumn {
        column: usize,
    },
    RemoveColumn {
        column: usize,
    },
}

// --- All of them ---

/// One part of what a file holds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "holds", rename_all = "snake_case")]
pub enum Content {
    Word(Word),
    Workbook(Workbook),
    Deck(Deck),
    Pdf(Pdf),
    Picture(Picture),
    Text(Text),
    Grid(Grid),
}

impl Content {
    /// Adds the next part. False if it is of something else.
    pub fn join(&mut self, next: Self) -> bool {
        match (self, next) {
            (Self::Word(all), Self::Word(next)) => {
                all.styles.extend(next.styles);
                all.blocks.extend(next.blocks);
            }
            (Self::Workbook(all), Self::Workbook(next)) => {
                all.sheets.extend(next.sheets);
                all.formats.extend(next.formats);
                all.cells.extend(next.cells);
                all.lines.extend(next.lines);
            }
            (Self::Deck(all), Self::Deck(next)) => {
                all.layouts.extend(next.layouts);
                all.slides.extend(next.slides);
            }
            (Self::Pdf(all), Self::Pdf(next)) => all.pages.extend(next.pages),
            (Self::Text(all), Self::Text(next)) => all.text.extend(next.text),
            (Self::Grid(all), Self::Grid(next)) => all.rows.extend(next.rows),
            _ => return false,
        }
        true
    }
}

/// Changes of one file, made one after another: each counts places as the one before it
/// left them. All are made, or none.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "steps", rename_all = "snake_case")]
pub enum Edits {
    Word(Vec<WordEdit>),
    Workbook(Vec<SheetEdit>),
    Deck(Vec<SlideEdit>),
    Pdf(Vec<Mark>),
    Picture(Vec<PictureEdit>),
    Text(Vec<TextEdit>),
    Grid(Vec<GridEdit>),
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn edits_look_as_the_guide_says() {
        let edits = json!({"kind": "word", "steps": [
            {"change": "type", "paragraph": 2, "seen": "one", "start": 0, "end": 3, "new": "two"},
            {"change": "format_paragraph", "paragraph": 2, "seen": "two", "noList": true},
        ]});
        let read: Edits = serde_json::from_value(edits).unwrap();
        let Edits::Word(steps) = read else {
            panic!("not of Word");
        };
        assert!(matches!(
            steps[1],
            WordEdit::FormatParagraph { no_list: true, .. }
        ));
        let extra =
            json!({"change": "remove_paragraph", "paragraph": 1, "seen": "", "force": true});
        assert!(serde_json::from_value::<WordEdit>(extra).is_err());
    }

    #[test]
    fn a_formula_is_the_same_only_if_it_means_the_same() {
        let formula = |text: &str| CellContent::Formula(text.into());
        for (a, b, same) in [
            ("sum( a1 , B2 )", "SUM(A1,B2)", true),
            ("IF(A1 > 1, 2, 3)", "if (A1>1,2,3)", true),
            ("\"New York\"", "\"NEWYORK\"", false),
            ("\"a\"&B1", "\"A\"&B1", false),
            ("\"a \"\"b\"\" c\"", "\"a \"\"B\"\" c\"", false),
            ("\"a\"\"\" & b1", "\"a\"\"\"&B1", true),
            ("'My Sheet'!a1", "'My Sheet'!A1", true),
            ("'My Sheet'!A1", "'MySheet'!A1", false),
            ("SUM(A1:B2 B1:C3)", "SUM(A1:B2B1:C3)", false),
        ] {
            assert_eq!(formula(a).arrives_as(&formula(b)), same, "{a} and {b}");
        }
    }

    /// What a client saw goes back with its edit, and has to be the same number.
    #[test]
    fn a_number_comes_back_as_it_went() {
        for number in [0.1 + 0.2, 1.0 / 3.0, 5e-324, 123_456_789.123_45, 1e21, 4.0] {
            let cell = CellContent::Number(number);
            let text = serde_json::to_string(&cell).unwrap();
            assert_eq!(serde_json::from_str::<CellContent>(&text).unwrap(), cell);
        }
    }

    #[test]
    fn parts_join_to_the_whole() {
        let part = |name: &str| {
            Content::Deck(Deck {
                width: 9,
                layouts: vec![Layout { name: name.into() }],
                ..Deck::default()
            })
        };
        let mut all = part("a");
        assert!(all.join(part("b")));
        let Content::Deck(deck) = &all else {
            panic!("not a deck");
        };
        assert_eq!((deck.width, deck.layouts.len()), (9, 2));
        assert!(!all.join(Content::Pdf(Pdf::default())));
    }
}
