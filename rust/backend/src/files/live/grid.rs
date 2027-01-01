//! A Google Sheet as the Sheets API gives it, a window at a time, and as the wire's
//! workbook. Rows and columns count from zero here, and the end of an area isn't in it.
use super::super::edit::Refusal;
use aulora_api::documents::{self as wire, Cell, CellContent, CellFormat, CellResult, Horizontal};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The structure of a spreadsheet, without its cells.
pub(super) const STRUCTURE: &str = "sheets(properties(sheetId,title,index,sheetType,hidden,\
    gridProperties(rowCount,columnCount,frozenRowCount,frozenColumnCount)),merges),\
    developerMetadata(metadataId,metadataKey,metadataValue)";
/// A window with what is in it.
pub(super) const WINDOW: &str = "sheets(properties(sheetId),data(startRow,startColumn,\
    rowData(values(userEnteredValue,effectiveValue,note,textFormatRuns,dataValidation,\
    pivotTable,userEnteredFormat(numberFormat,\
    backgroundColorStyle,horizontalAlignment,wrapStrategy,textFormat(foregroundColorStyle,\
    fontFamily,fontSize,bold,italic,strikethrough,underline)))),\
    rowMetadata(pixelSize,hiddenByUser,hiddenByFilter),\
    columnMetadata(pixelSize,hiddenByUser,hiddenByFilter)))";
/// The key of what edits leave behind.
pub(super) const KEY: &str = "aulora";
/// How wide a column and how high a row is that nobody has changed, in pixels.
pub(super) const USUAL: (u32, u32) = (100, 21);

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawBook {
    sheets: Vec<RawSheet>,
    developer_metadata: Vec<RawMetadata>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawMetadata {
    metadata_id: i64,
    metadata_key: String,
    metadata_value: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawSheet {
    properties: RawProperties,
    merges: Vec<RawArea>,
    data: Vec<RawData>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawProperties {
    sheet_id: i64,
    title: String,
    index: usize,
    sheet_type: String,
    hidden: bool,
    grid_properties: RawGrid,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawGrid {
    row_count: u32,
    column_count: u32,
    frozen_row_count: u32,
    frozen_column_count: u32,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawArea {
    start_row_index: u32,
    end_row_index: u32,
    start_column_index: u32,
    end_column_index: u32,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawData {
    start_row: u32,
    start_column: u32,
    row_data: Vec<RawRow>,
    row_metadata: Vec<RawSize>,
    column_metadata: Vec<RawSize>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawRow {
    values: Vec<RawCell>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawSize {
    pixel_size: Option<u32>,
    hidden_by_user: bool,
    hidden_by_filter: bool,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawCell {
    user_entered_value: Option<RawValue>,
    effective_value: Option<RawValue>,
    user_entered_format: Option<RawFormat>,
    note: Option<String>,
    text_format_runs: Option<Value>,
    data_validation: Option<Value>,
    pivot_table: Option<Value>,
}

impl RawCell {
    /// What the cell has that isn't shown here, and that goes with it all the same.
    fn unseen(&self) -> Option<String> {
        let rest = (
            &self.note,
            &self.text_format_runs,
            &self.data_validation,
            &self.pivot_table,
        );
        let none = matches!(rest, (None, None, None, None));
        (!none).then(|| serde_json::to_string(&rest).unwrap_or_default())
    }

    /// The looks of parts of its text, as Google says them.
    fn runs(&self) -> Option<String> {
        let runs = self.text_format_runs.as_ref()?;
        let none = runs.as_array().is_some_and(Vec::is_empty);
        (!none).then(|| runs.to_string())
    }

    /// Whether its text looks one way in one part and another way in the next. Each entry goes to
    /// the next one, and the first is left out if it says nothing.
    fn is_parted(&self) -> bool {
        let runs = self.text_format_runs.as_ref().and_then(Value::as_array);
        let runs = runs.map_or(&[][..], Vec::as_slice);
        let late = |run: &Value| run["startIndex"].as_u64().is_some_and(|at| at > 0);
        runs.len() > 1 || runs.iter().any(late)
    }
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawValue {
    number_value: Option<f64>,
    string_value: Option<String>,
    bool_value: Option<bool>,
    formula_value: Option<String>,
    error_value: Option<RawError>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawError {
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawFormat {
    number_format: Option<RawNumber>,
    background_color_style: Option<Value>,
    horizontal_alignment: Option<String>,
    wrap_strategy: Option<String>,
    text_format: RawText,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawNumber {
    #[serde(rename = "type")]
    kind: Option<String>,
    pattern: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawColor {
    /// Nothing for one of the document's own colours, which have names.
    rgb_color: Option<RawRgb>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawRgb {
    red: f64,
    green: f64,
    blue: f64,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct RawText {
    foreground_color_style: Option<Value>,
    font_family: Option<String>,
    font_size: Option<f64>,
    bold: Option<bool>,
    italic: Option<bool>,
    strikethrough: Option<bool>,
    underline: Option<bool>,
}

// --- Places ---

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Area {
    pub top: u32,
    pub left: u32,
    pub bottom: u32,
    pub right: u32,
}

impl Area {
    pub fn holds(&self, row: u32, column: u32) -> bool {
        (self.top..self.bottom).contains(&row) && (self.left..self.right).contains(&column)
    }

    pub fn cells(&self) -> u64 {
        let side = |from: u32, to: u32| u64::from(to.saturating_sub(from));
        side(self.top, self.bottom) * side(self.left, self.right)
    }

    /// Such as `B2:C5`.
    pub fn name(&self) -> String {
        let first = cell_name(self.top, self.left);
        let last = cell_name(self.bottom - 1, self.right - 1);
        if first == last {
            first
        } else {
            format!("{first}:{last}")
        }
    }
}

/// `A` is 0.
fn letters(mut column: u32) -> String {
    let mut name = Vec::new();
    loop {
        name.push(b'A' + (column % 26) as u8);
        match (column / 26).checked_sub(1) {
            Some(rest) => column = rest,
            None => break,
        }
    }
    name.iter().rev().map(|b| char::from(*b)).collect()
}

pub(super) fn cell_name(row: u32, column: u32) -> String {
    format!("{}{}", letters(column), row + 1)
}

/// The letters and digits of `B7`, `B` or `7`, either of which can be missing.
fn corner(text: &str) -> Option<(Option<u32>, Option<u32>)> {
    let split = text
        .find(|c: char| !c.is_ascii_uppercase())
        .unwrap_or(text.len());
    let (name, digits) = text.split_at(split);
    if text.is_empty() || name.len() > 3 || digits.len() > 8 {
        return None;
    }
    let column = name
        .bytes()
        .fold(0u32, |sum, b| sum * 26 + u32::from(b - b'A') + 1);
    let row = match digits {
        "" => None,
        digits if digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) => {
            return None;
        }
        digits => Some(digits.parse::<u32>().ok()? - 1),
    };
    Some((row, column.checked_sub(1)))
}

pub(super) const PLACE: &str = "that place isn't in the sheet";

fn no<T>(why: &'static str) -> Result<T, Refusal> {
    Err(Refusal::No(why.into()))
}

pub(super) fn cell(text: &str) -> Result<(u32, u32), Refusal> {
    match corner(text) {
        Some((Some(row), Some(column))) => Ok((row, column)),
        _ => no(PLACE),
    }
}

/// Such as `B2:C5`, or one cell.
pub(super) fn area(text: &str) -> Result<Area, Refusal> {
    let (first, last) = text.split_once(':').unwrap_or((text, text));
    let ((top, left), (bottom, right)) = (cell(first)?, cell(last)?);
    if top > bottom || left > right {
        return no(PLACE);
    }
    Ok(Area {
        top,
        left,
        bottom: bottom + 1,
        right: right + 1,
    })
}

/// Such as `3:4`, or `B:D` for columns.
pub(super) fn span(text: &str, columns: bool) -> Result<(u32, u32), Refusal> {
    let (first, last) = text.split_once(':').unwrap_or((text, text));
    let one = |text: &str| match (corner(text), columns) {
        (Some((Some(row), None)), false) => Ok(row),
        (Some((None, Some(column))), true) => Ok(column),
        _ => no(PLACE),
    };
    let (first, last) = (one(first)?, one(last)?);
    if first > last {
        return no(PLACE);
    }
    Ok((first, last + 1))
}

/// A sheet's name in front of a range, as Google reads it.
pub(super) fn within(title: &str, area: &Area) -> String {
    format!("'{}'!{}", title.replace('\'', "''"), area.name())
}

// --- What was read ---

#[derive(Clone, Debug)]
pub(super) struct Info {
    pub id: i64,
    pub title: String,
    pub hidden: bool,
    /// False for a chart that has a sheet of its own.
    pub grid: bool,
    pub rows: u32,
    pub columns: u32,
    pub frozen: (u32, u32),
    pub merges: Vec<Area>,
}

#[derive(Clone, Debug)]
pub(super) struct Book {
    /// In the order of their tabs.
    pub sheets: Vec<Info>,
    /// What edits left, by ID and value.
    pub marks: Vec<(i64, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Held {
    pub content: CellContent,
    result: Option<CellResult>,
    /// Its place in [`Window::formats`] and in [`Window::rests`]. The first is none.
    format: u32,
    /// See [`RawCell::unseen`].
    unseen: Option<String>,
    /// Which of its letters look another way than the cell. They go with its value.
    runs: Option<String>,
    is_parted: bool,
}

/// What a format says that a [`CellFormat`] can't: the kind of its numbers, all that Google says of its
/// two colours, and how it wraps.
type Rest = [Option<String>; 4];

#[derive(Clone, Debug)]
pub(super) struct Window {
    pub sheet: i64,
    pub area: Area,
    pub cells: BTreeMap<(u32, u32), Held>,
    formats: Vec<CellFormat>,
    rests: Vec<Rest>,
    columns: Vec<wire::Column>,
    rows: Vec<wire::Row>,
}

impl RawFormat {
    fn rest(&self) -> Rest {
        let all = |color: &Option<Value>| color.as_ref().map(Value::to_string);
        [
            self.number_format.as_ref().and_then(|it| it.kind.clone()),
            all(&self.background_color_style),
            all(&self.text_format.foreground_color_style),
            self.wrap_strategy.clone(),
        ]
    }
}

/// What each row or column holds, by its number, see [`Window::lines`].
pub(super) type Lines = BTreeMap<u32, Vec<(u32, String)>>;
/// Cells that say something of their look, by row and column.
pub(super) type Looks = BTreeMap<(u32, u32), (CellFormat, Rest)>;
/// A column or a row, how wide or high it is if somebody has changed that, and whether it is hidden.
pub(super) type Size = (u32, Option<f64>, bool);

fn color(raw: Option<&Value>) -> Option<String> {
    let rgb = RawColor::deserialize(raw?).ok()?.rgb_color?;
    let part = |value: f64| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    let (red, green, blue) = (part(rgb.red), part(rgb.green), part(rgb.blue));
    Some(format!("{red:02x}{green:02x}{blue:02x}"))
}

fn format(raw: &RawFormat) -> CellFormat {
    let text = &raw.text_format;
    CellFormat {
        number: raw.number_format.as_ref().and_then(|it| it.pattern.clone()),
        bold: text.bold,
        italic: text.italic,
        underline: text.underline,
        strike: text.strikethrough,
        size: text.font_size,
        color: color(text.foreground_color_style.as_ref()),
        font: text.font_family.clone(),
        fill: color(raw.background_color_style.as_ref()),
        align: raw
            .horizontal_alignment
            .as_deref()
            .and_then(|name| match name {
                "LEFT" => Some(Horizontal::Left),
                "CENTER" => Some(Horizontal::Center),
                "RIGHT" => Some(Horizontal::Right),
                _ => None,
            }),
        wrap: raw.wrap_strategy.as_deref().map(|name| name == "WRAP"),
    }
}

/// As a spreadsheet writes it.
fn error(kind: &str) -> &'static str {
    match kind {
        "NULL_VALUE" => "#NULL!",
        "DIVIDE_BY_ZERO" => "#DIV/0!",
        "VALUE" => "#VALUE!",
        "REF" => "#REF!",
        "NAME" => "#NAME?",
        "NUM" => "#NUM!",
        "N_A" => "#N/A",
        _ => "#ERROR!",
    }
}

fn content(raw: Option<&RawValue>) -> CellContent {
    let Some(raw) = raw else {
        return CellContent::Empty;
    };
    if let Some(formula) = &raw.formula_value {
        let formula = formula.strip_prefix('=').unwrap_or(formula);
        CellContent::Formula(formula.to_owned())
    } else if let Some(number) = raw.number_value {
        CellContent::Number(number)
    } else if let Some(text) = &raw.string_value {
        CellContent::Text(text.clone())
    } else if let Some(value) = raw.bool_value {
        CellContent::Bool(value)
    } else if let Some(found) = &raw.error_value {
        CellContent::Error(error(&found.kind).into())
    } else {
        CellContent::Empty
    }
}

fn result(raw: Option<&RawValue>) -> CellResult {
    let loading = raw.and_then(|raw| raw.error_value.as_ref());
    if loading.is_some_and(|found| found.kind == "LOADING") {
        return CellResult::Unknown {
            why: "Google is still working it out".into(),
        };
    }
    CellResult::Known {
        value: content(raw),
        differs: Vec::new(),
    }
}

fn odd<E>(_: E) -> Refusal {
    Refusal::No("Google's answer can't be read".into())
}

pub(super) fn read_book(bytes: &[u8]) -> Result<Book, Refusal> {
    let raw: RawBook = serde_json::from_slice(bytes).map_err(odd)?;
    let mut sheets: Vec<(usize, Info)> = Vec::new();
    for sheet in raw.sheets {
        let known = sheet.properties;
        let grid = known.grid_properties;
        let merges = sheet.merges.iter().map(|it| Area {
            top: it.start_row_index,
            left: it.start_column_index,
            bottom: it.end_row_index,
            right: it.end_column_index,
        });
        let info = Info {
            id: known.sheet_id,
            title: known.title,
            hidden: known.hidden,
            grid: matches!(known.sheet_type.as_str(), "" | "GRID"),
            rows: grid.row_count,
            columns: grid.column_count,
            frozen: (grid.frozen_row_count, grid.frozen_column_count),
            merges: merges.filter(|area| area.cells() > 0).collect(),
        };
        sheets.push((known.index, info));
    }
    sheets.sort_by_key(|(index, _)| *index);
    let marks = raw.developer_metadata.into_iter();
    let marks = marks.filter(|it| it.metadata_key == KEY);
    Ok(Book {
        sheets: sheets.into_iter().map(|(_, info)| info).collect(),
        marks: marks
            .map(|it| (it.metadata_id, it.metadata_value))
            .collect(),
    })
}

/// What was read of the areas that were asked for, in the same order.
pub(super) fn read_windows(bytes: &[u8], asked: &[(i64, Area)]) -> Result<Vec<Window>, Refusal> {
    let raw: RawBook = serde_json::from_slice(bytes).map_err(odd)?;
    let mut windows = Vec::with_capacity(asked.len());
    for (at, (sheet, area)) in asked.iter().enumerate() {
        // Each sheet has as many as were asked for of it, in that order.
        let earlier = asked[..at].iter().filter(|(other, _)| other == sheet);
        let mut found = raw.sheets.iter();
        let found = found.find(|it| it.properties.sheet_id == *sheet);
        let data = found.and_then(|it| it.data.get(earlier.count()));
        let data = data.filter(|it| (it.start_row, it.start_column) == (area.top, area.left));
        windows.push(window(*sheet, *area, data.ok_or(()).map_err(odd)?));
    }
    Ok(windows)
}

/// The place of a format among those that are known.
fn placed(
    formats: &mut Vec<CellFormat>,
    rests: &mut Vec<Rest>,
    look: CellFormat,
    rest: Rest,
) -> u32 {
    let mut same = formats.iter().zip(rests.iter());
    let same = same.rposition(|(own, other)| *own == look && *other == rest);
    let at = same.unwrap_or_else(|| {
        formats.push(look);
        rests.push(rest);
        formats.len() - 1
    });
    u32::try_from(at).unwrap_or(0)
}

/// A letter is about seven pixels wide, with five around all of them. Nothing for the usual width.
fn width(pixels: u32) -> Option<f64> {
    let own = (pixels != USUAL.0).then_some(pixels)?;
    Some((f64::from(own) - 5.0).max(0.0) / 7.0)
}

/// In points.
fn height(pixels: u32) -> Option<f64> {
    let own = (pixels != USUAL.1).then_some(pixels)?;
    Some(f64::from(own) * 0.75)
}

fn window(sheet: i64, area: Area, raw: &RawData) -> Window {
    let (mut formats, mut rests) = (vec![CellFormat::default()], vec![Rest::default()]);
    let mut cells = BTreeMap::new();
    for (row, found) in (area.top..area.bottom).zip(&raw.row_data) {
        for (column, cell) in (area.left..area.right).zip(&found.values) {
            let raw = cell.user_entered_format.as_ref();
            let (look, rest) = (raw.map(format), raw.map(RawFormat::rest));
            let (look, rest) = (look.unwrap_or_default(), rest.unwrap_or_default());
            let format = placed(&mut formats, &mut rests, look, rest);
            let content = content(cell.user_entered_value.as_ref());
            let unseen = cell.unseen();
            if content == CellContent::Empty && format == 0 && unseen.is_none() {
                continue;
            }
            let result = matches!(content, CellContent::Formula(_))
                .then(|| result(cell.effective_value.as_ref()));
            let held = Held {
                content,
                result,
                format,
                unseen,
                runs: cell.runs(),
                is_parted: cell.is_parted(),
            };
            cells.insert((row, column), held);
        }
    }
    let hidden = |size: &RawSize| size.hidden_by_user || size.hidden_by_filter;
    let columns = (area.left..area.right).zip(&raw.column_metadata);
    let columns = columns.filter_map(|(column, size)| {
        let width = size.pixel_size.and_then(width);
        (width.is_some() || hidden(size)).then(|| wire::Column {
            first: column + 1,
            last: column + 1,
            width,
            hidden: hidden(size),
        })
    });
    let rows = (area.top..area.bottom).zip(&raw.row_metadata);
    let rows = rows.filter_map(|(row, size)| {
        let height = size.pixel_size.and_then(height);
        (height.is_some() || hidden(size)).then(|| wire::Row {
            row: row + 1,
            height,
            hidden: hidden(size),
        })
    });
    Window {
        sheet,
        area,
        columns: columns.collect(),
        rows: rows.collect(),
        cells,
        formats,
        rests,
    }
}

/// What `wanted` names from the first, and everything else from the second.
fn mixed(
    wanted: &CellFormat,
    (new, new_rest): (CellFormat, Rest),
    (old, old_rest): (CellFormat, Rest),
) -> (CellFormat, Rest) {
    fn of<T, U>(wanted: &Option<T>, new: Option<U>, old: Option<U>) -> Option<U> {
        if wanted.is_some() { new } else { old }
    }
    let ([kind, fill, ink, wrap], [old_kind, old_fill, old_ink, old_wrap]) = (new_rest, old_rest);
    let look = CellFormat {
        number: of(&wanted.number, new.number, old.number),
        bold: of(&wanted.bold, new.bold, old.bold),
        italic: of(&wanted.italic, new.italic, old.italic),
        underline: of(&wanted.underline, new.underline, old.underline),
        strike: of(&wanted.strike, new.strike, old.strike),
        size: of(&wanted.size, new.size, old.size),
        color: of(&wanted.color, new.color, old.color),
        font: of(&wanted.font, new.font, old.font),
        fill: of(&wanted.fill, new.fill, old.fill),
        align: of(&wanted.align, new.align, old.align),
        wrap: of(&wanted.wrap, new.wrap, old.wrap),
    };
    let rest = [
        of(&wanted.number, kind, old_kind),
        of(&wanted.fill, fill, old_fill),
        of(&wanted.color, ink, old_ink),
        of(&wanted.wrap, wrap, old_wrap),
    ];
    (look, rest)
}

/// Whether a cell looks as an edit wanted it to, in everything that it named.
fn shows(wanted: &CellFormat, found: &CellFormat) -> bool {
    let mark = |wanted: Option<bool>, found: Option<bool>| {
        wanted.is_none_or(|wanted| wanted == found.unwrap_or_default())
    };
    let text = |wanted: &Option<String>, found: &Option<String>| {
        let plain = |text: &Option<String>| text.clone().unwrap_or_default().to_ascii_lowercase();
        wanted.is_none() || plain(wanted) == plain(found)
    };
    let side = |side: Option<Horizontal>| side.filter(|side| *side != Horizontal::General);
    // The letters of a format can mean something else as capitals.
    let number = |own: &Option<String>| usual(own.as_deref()).to_owned();
    (wanted.number.is_none() || number(&wanted.number) == number(&found.number))
        && mark(wanted.bold, found.bold)
        && mark(wanted.italic, found.italic)
        && mark(wanted.underline, found.underline)
        && mark(wanted.strike, found.strike)
        && mark(wanted.wrap, found.wrap)
        && (wanted.size.is_none() || wanted.size == found.size)
        && text(&wanted.color, &found.color)
        && text(&wanted.fill, &found.fill)
        && text(&wanted.font, &found.font)
        && (wanted.align.is_none() || side(wanted.align) == side(found.align))
}

/// The format of a cell under the name that the wire has for one without any.
pub(super) fn usual(pattern: Option<&str>) -> &str {
    pattern.filter(|own| !own.is_empty()).unwrap_or("General")
}

#[cfg(test)]
thread_local! {
    /// How often this thread has worked out what the lines of a window hold.
    pub(super) static WORKED_OUT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Window {
    pub fn content(&self, row: u32, column: u32) -> CellContent {
        let held = self.cells.get(&(row, column));
        held.map_or(CellContent::Empty, |held| held.content.clone())
    }

    /// What each row holds, or each column, by its number, to see whether any was added or taken
    /// away. Those that hold nothing are left out.
    pub fn lines(&self, columns: bool) -> Lines {
        #[cfg(test)]
        WORKED_OUT.set(WORKED_OUT.get() + 1);
        let mut lines = Lines::new();
        for ((row, column), held) in &self.cells {
            if held.content == CellContent::Empty {
                continue;
            }
            let (at, other) = if columns {
                (*column, *row)
            } else {
                (*row, *column)
            };
            let line = lines.entry(at).or_default();
            line.push((other, format!("{:?}", held.content)));
        }
        lines
    }

    /// How the cells of an area look in what `wanted` says, but for those that say nothing. None
    /// if the window doesn't show all of it.
    pub fn looks(&self, area: &Area, wanted: &CellFormat) -> Option<Looks> {
        let own = &self.area;
        let is_shown = own.top <= area.top
            && own.left <= area.left
            && own.bottom >= area.bottom
            && own.right >= area.right;
        let said = |held: &Held| {
            let look = self.formats.get(held.format as usize)?;
            let [kind, fill, ink, wrap] = self.rests.get(held.format as usize)?.clone();
            fn kept<T, U: Clone>(wanted: &Option<T>, held: &Option<U>) -> Option<U> {
                held.clone().filter(|_| wanted.is_some())
            }
            let look = CellFormat {
                number: kept(&wanted.number, &look.number),
                bold: kept(&wanted.bold, &look.bold),
                italic: kept(&wanted.italic, &look.italic),
                underline: kept(&wanted.underline, &look.underline),
                strike: kept(&wanted.strike, &look.strike),
                size: kept(&wanted.size, &look.size),
                color: kept(&wanted.color, &look.color),
                font: kept(&wanted.font, &look.font),
                fill: kept(&wanted.fill, &look.fill),
                align: kept(&wanted.align, &look.align),
                wrap: kept(&wanted.wrap, &look.wrap),
            };
            let rest = [
                kept(&wanted.number, &kind),
                kept(&wanted.fill, &fill),
                kept(&wanted.color, &ink),
                kept(&wanted.wrap, &wrap),
            ];
            let says = look != CellFormat::default() || rest.iter().any(Option::is_some);
            says.then_some((look, rest))
        };
        let inside = self.cells.iter();
        let inside = inside.filter(|((row, column), _)| area.holds(*row, *column));
        let looks = inside.filter_map(|(place, held)| Some((*place, said(held)?)));
        is_shown.then(|| looks.collect())
    }

    /// How a cell shows numbers: the format, and its kind where Google says no more. None if the
    /// window doesn't show it.
    pub fn number(&self, row: u32, column: u32) -> Option<(Option<&str>, Option<&str>)> {
        if !self.area.holds(row, column) {
            return None;
        }
        let held = self.cells.get(&(row, column));
        let look = held.and_then(|held| self.formats.get(held.format as usize));
        let pattern = look.and_then(|look| look.number.as_deref());
        let rest = held.and_then(|held| self.rests.get(held.format as usize));
        Some((pattern, rest.and_then(|rest| rest[0].as_deref())))
    }

    /// Which letters of a cell look another way than the rest. `None` if the window doesn't show the
    /// cell, and `Some(None)` if there are none.
    pub fn runs(&self, row: u32, column: u32) -> Option<Option<&str>> {
        let held = self.cells.get(&(row, column));
        let runs = held.and_then(|held| held.runs.as_deref());
        self.area.holds(row, column).then_some(runs)
    }

    fn cell(&mut self, place: (u32, u32)) -> &mut Held {
        self.cells.entry(place).or_insert_with(|| Held {
            content: CellContent::Empty,
            result: None,
            format: 0,
            unseen: None,
            runs: None,
            is_parted: false,
        })
    }

    // What somebody has done since they saw this window. Whatever others have done meanwhile stays out
    // of it: the person hasn't seen that.

    /// They wrote this into a cell.
    pub fn write(&mut self, place: (u32, u32), content: CellContent) {
        if self.area.holds(place.0, place.1) {
            let held = self.cell(place);
            (held.content, held.result) = (content, None);
            (held.runs, held.is_parted) = (None, false);
        }
    }

    /// They gave these cells a look. `now` is the same window as it was read after that. Only those that
    /// show just that look there have it here: any other one can be somebody else's.
    pub fn dress(&mut self, area: &Area, wanted: &CellFormat, now: &Self) {
        let look = |window: &Self, place: &(u32, u32)| {
            let at = window.cells.get(place).map_or(0, |held| held.format) as usize;
            let look = window.formats.get(at).cloned().unwrap_or_default();
            (look, window.rests.get(at).cloned().unwrap_or_default())
        };
        let places = self.cells.keys().chain(now.cells.keys());
        let places = places.filter(|(row, column)| area.holds(*row, *column));
        let places: BTreeSet<(u32, u32)> = places.copied().collect();
        for place in places {
            let new = look(now, &place);
            if !self.area.holds(place.0, place.1) || !shows(wanted, &new.0) {
                continue;
            }
            let (own, rest) = mixed(wanted, new, look(self, &place));
            let at = placed(&mut self.formats, &mut self.rests, own, rest);
            self.cell(place).format = at;
        }
    }

    /// They gave these columns, or these rows, a size in pixels.
    pub fn resize(
        &mut self,
        columns: bool,
        (from, to): (u32, u32),
        pixels: u32,
        now: &Self,
    ) -> Option<()> {
        let is = |size: &Size, line: u32| size.0 == line;
        let (shown, wanted) = match columns {
            true => ((self.area.left, self.area.right), width(pixels)),
            false => ((self.area.top, self.area.bottom), height(pixels)),
        };
        for line in from.max(shown.0)..to.min(shown.1) {
            let sizes = now.sizes(columns, (line, line + 1))?;
            let found = sizes.iter().find(|size| is(size, line));
            if found.and_then(|size| size.1) != wanted {
                continue;
            }
            let own = self.sizes(columns, (line, line + 1))?;
            let hidden = own.iter().any(|size| is(size, line) && size.2);
            let kept = wanted.is_some() || hidden;
            if columns {
                self.columns.retain(|own| own.first != line + 1);
                self.columns.extend(kept.then(|| wire::Column {
                    first: line + 1,
                    last: line + 1,
                    width: wanted,
                    hidden,
                }));
            } else {
                self.rows.retain(|own| own.row != line + 1);
                self.rows.extend(kept.then(|| wire::Row {
                    row: line + 1,
                    height: wanted,
                    hidden,
                }));
            }
        }
        self.columns.sort_unstable_by_key(|own| own.first);
        self.rows.sort_unstable_by_key(|own| own.row);
        Some(())
    }

    /// The widths of these columns, or the heights of these rows, and whether they are hidden.
    /// None if the window doesn't show them all.
    pub fn sizes(&self, columns: bool, (from, to): (u32, u32)) -> Option<Vec<Size>> {
        let shown = match columns {
            true => (self.area.left, self.area.right),
            false => (self.area.top, self.area.bottom),
        };
        let sizes: Vec<Size> = match columns {
            true => {
                let all = self.columns.iter();
                all.map(|own| (own.first - 1, own.width, own.hidden))
                    .collect()
            }
            false => {
                let all = self.rows.iter();
                all.map(|own| (own.row - 1, own.height, own.hidden))
                    .collect()
            }
        };
        let inside = sizes.into_iter().filter(|(at, ..)| (from..to).contains(at));
        (shown.0 <= from && to <= shown.1).then(|| inside.collect())
    }

    /// Whether both hold the same in this row, or in this column, down to notes and looks.
    /// What a formula gives doesn't count: that changes with other cells.
    pub fn agrees(&self, other: &Self, columns: bool, line: u32) -> bool {
        let held = |window: &Self| -> Vec<_> {
            let (first, last) = if columns { (0, u32::MAX) } else { (line, line) };
            let cells = window.cells.range((first, 0)..=(last, u32::MAX));
            let cells = cells.filter(|((_, column), _)| !columns || *column == line);
            let cells = cells.map(|(place, held)| {
                let look = window.formats.get(held.format as usize).cloned();
                let rest = window.rests.get(held.format as usize).cloned();
                (
                    *place,
                    held.content.clone(),
                    look,
                    rest,
                    held.unseen.clone(),
                )
            });
            cells.collect()
        };
        held(self) == held(other)
    }

    pub fn weight(&self) -> usize {
        let text = |held: &Held| {
            let own = match &held.content {
                CellContent::Text(text) | CellContent::Formula(text) => text.len(),
                _ => 0,
            };
            let runs = held.runs.as_ref().map_or(0, String::len);
            own + runs + held.unseen.as_ref().map_or(0, String::len)
        };
        self.cells
            .values()
            .map(|held| 160 + text(held))
            .sum::<usize>()
            + 1024
    }
}

/// What a window shows above this row, with the formats behind so many others.
fn shown(at: usize, window: &Window, above: u32, others: usize) -> wire::Cells {
    // A cell with nothing but a note looks empty.
    let is_shown = |held: &Held| held.content != CellContent::Empty || held.format != 0;
    let cells = window.cells.range(..(above, 0));
    let cells = cells.filter(|(_, held)| is_shown(held));
    let parted = cells.clone().filter(|(_, held)| held.is_parted);
    let parted = parted.map(|((row, column), _)| cell_name(*row, *column));
    let others = u32::try_from(others).unwrap_or(0);
    let cells = cells.map(|((row, column), held)| Cell {
        at: cell_name(*row, *column),
        holds: held.content.clone(),
        result: held.result.clone(),
        // The first one is none, wherever it stands.
        format: match held.format {
            0 => 0,
            own => own + others,
        },
    });
    wire::Cells {
        sheet: at,
        cells: cells.collect(),
        parted: parted.collect(),
    }
}

/// All sheets, and what the window shows of one of them. `heads` are the first rows of the same columns, for
/// a window that begins further down: **what a column is called comes along,** so that whoever compares two
/// readings of cells far below sees that it is called something else by now.
pub(super) fn workbook(book: &Book, window: &Window, heads: Option<&Window>) -> wire::Workbook {
    let at = book.sheets.iter().position(|it| it.id == window.sheet);
    let sheets = book.sheets.iter().map(|info| {
        let shown = info.id == window.sheet;
        wire::Sheet {
            name: info.title.clone(),
            hidden: info.hidden,
            cells: info.grid,
            columns: if shown {
                window.columns.clone()
            } else {
                Vec::new()
            },
            rows: if shown {
                window.rows.clone()
            } else {
                Vec::new()
            },
            merged: info.merges.iter().map(Area::name).collect(),
            frozen: info.frozen,
        }
    });
    let at = at.unwrap_or(0);
    let mut formats = window.formats.clone();
    let mut cells = vec![shown(at, window, u32::MAX, 0)];
    if let Some(heads) = heads {
        // Those that are in the window too are there already.
        cells.push(shown(at, heads, window.area.top, formats.len()));
        formats.extend(heads.formats.iter().cloned());
    }
    wire::Workbook {
        sheets: sheets.collect(),
        formats,
        cells,
        // Google has the format of each cell.
        lines: Vec::new(),
        // Google counts as Excel usually does, from March 1900 on.
        from_1904: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_text_with_two_looks_is_known() {
        let is = |runs: serde_json::Value| {
            let cell = serde_json::json!({"textFormatRuns": runs});
            serde_json::from_value::<RawCell>(cell).unwrap().is_parted()
        };
        let bold = serde_json::json!({"bold": true});
        assert!(is(
            serde_json::json!([{"format": {}}, {"startIndex": 5, "format": bold}])
        ));
        assert!(is(serde_json::json!([{"startIndex": 5, "format": bold}])));
        assert!(!is(serde_json::json!([{"format": bold}])));
        assert!(!is(serde_json::Value::Null) && !RawCell::default().is_parted());
    }

    /// Council 9, 508 of seat 5, and 501 of seat 4.
    #[test]
    fn a_window_far_down_comes_with_what_its_columns_are_called() {
        let text = |text: &str| json!({"userEnteredValue": {"stringValue": text}});
        let bold = json!({"textFormat": {"bold": true}});
        let mut hours = text("Hours");
        hours["userEnteredFormat"] = bold;
        let mut red = text("June");
        red["userEnteredFormat"] = json!({"textFormat": {"italic": true}});
        let filtered = json!({"hiddenByFilter": true});
        let far = json!({"startRow": 5, "rowData": [{"values": [red]}, {"values": [text("July")]}],
            "rowMetadata": [{}, filtered]});
        // The sixth row is in both.
        let heads =
            json!({"rowData": [{"values": [hours]}, {}, {}, {}, {}, {"values": [text("June")]}]});
        let raw = json!({"sheets": [{"properties": {"sheetId": 0}, "data": [far, heads]}]});
        let areas = ["A6:A7", "A1:A6"].map(|name| (0, area(name).unwrap()));
        let found = read_windows(raw.to_string().as_bytes(), &areas).unwrap();
        let info = Info {
            id: 0,
            title: "Costs".into(),
            hidden: false,
            grid: true,
            rows: 7,
            columns: 1,
            frozen: (0, 0),
            merges: vec![],
        };
        let book = Book {
            sheets: vec![info],
            marks: vec![],
        };
        let read = workbook(&book, &found[0], Some(&found[1]));
        let cells = read.cells.iter().flat_map(|part| &part.cells);
        let cells: Vec<_> = cells
            .map(|cell| {
                let look = &read.formats[cell.format as usize];
                (cell.at.as_str(), look.bold, look.italic)
            })
            .collect();
        let wanted = [
            ("A6", None, Some(true)),
            ("A7", None, None),
            ("A1", Some(true), None),
        ];
        assert_eq!(cells, wanted);
        // What a filter hides is said, too.
        let rows = read.sheets[0].rows.iter();
        let hidden: Vec<u32> = rows.filter(|row| row.hidden).map(|row| row.row).collect();
        assert_eq!(hidden, [7]);
        assert_eq!(workbook(&book, &found[0], None).cells.len(), 1);
    }

    #[test]
    fn places_are_read_and_written_as_in_a_spreadsheet() {
        for (name, row, column) in [
            ("A1", 0, 0),
            ("Z9", 8, 25),
            ("AA10", 9, 26),
            ("ZZZ1", 0, 18277),
        ] {
            assert_eq!(cell(name).unwrap(), (row, column));
            assert_eq!(cell_name(row, column), name);
        }
        for odd in [
            "", "A", "1", "a1", "A0", "A01", "AAAA1", "A1:", "A-1", "Ä1", "A1 ",
        ] {
            assert!(cell(odd).is_err(), "{odd}");
        }
        assert_eq!(area("B2:C5").unwrap().name(), "B2:C5");
        assert_eq!(area("B2").unwrap().cells(), 1);
        assert!(area("C5:B2").is_err());
        assert_eq!(span("3:4", false).unwrap(), (2, 4));
        assert_eq!(span("B", true).unwrap(), (1, 2));
        assert!(span("3:4", true).is_err() && span("B:3", true).is_err());
        let quoted = within("It's", &area("A1").unwrap());
        assert_eq!(quoted, "'It''s'!A1");
    }
}
