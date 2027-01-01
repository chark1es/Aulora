//! Changes in the wire's words as requests of the Sheets API. Google makes them one after
//! another, and so does the wire count: each step names places as the one before left them.
use super::super::edit::Refusal;
use super::grid::{Area, Book, Info, PLACE, USUAL, area, cell, span};
use aulora_api::documents::{CellContent, CellFormat, Horizontal, SheetEdit};
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

/// Google keeps no more letters in a cell.
const LETTERS: usize = 50_000;
/// Rows or columns that one step adds.
const MORE: u32 = 5000;
const MERGED: u64 = 10_000;

fn no<T>(why: &'static str) -> Result<T, Refusal> {
    Err(Refusal::No(why.into()))
}

/// Rows or columns that were added or taken away: where, how many, and which of the two.
#[derive(Clone, Copy)]
struct Shift {
    at: u32,
    count: u32,
    added: bool,
}

/// Where a line was before all of them. None for one that is new.
fn before(shifts: &[Shift], mut line: u32) -> Option<u32> {
    for shift in shifts.iter().rev() {
        if line < shift.at {
            continue;
        }
        if !shift.added {
            line += shift.count;
        } else if line < shift.at + shift.count {
            return None;
        } else {
            line -= shift.count;
        }
    }
    Some(line)
}

struct Sheet {
    info: Info,
    /// What it was called before this edit.
    was: String,
    /// It was there when this began.
    old: bool,
    rows: Vec<Shift>,
    columns: Vec<Shift>,
}

/// What a sheet was called when somebody saw it, and how many rows and columns it had.
pub(super) struct Tab {
    pub name: String,
    pub size: (u32, u32),
}

/// Sheets by their numbers, which stay when somebody renames one.
pub(super) type Tabs = HashMap<i64, Tab>;

/// A cell that is set, where it was before this edit and where it is after it.
pub(super) struct Written {
    pub sheet: i64,
    pub row: u32,
    pub column: u32,
    pub content: CellContent,
    /// The format that its number is meant in, `General` for none, if anybody says so.
    pub number: Option<String>,
    /// This edit gives it that format. Google can write it in another way then.
    pub formatted: bool,
}

/// Cells of a sheet that become one, and those of them that are empty by now.
type Merge = (i64, Area, HashSet<(u32, u32)>);

/// What has to be as the person saw it, in places from before the edit. **Whatever a step reads,
/// replaces or takes away is here, or [`exact`](Self::exact) is set.**
#[derive(Default)]
pub(super) struct Needs {
    /// Something of it is compared with nothing: what a formula reads, borders and rules that go
    /// with a row, the order of the sheets. So it may only be made to the very version that the
    /// person saw.
    pub exact: bool,
    /// Places are others after it, or something is there that no window shows. So what the person saw
    /// before it says nothing of what is there afterwards.
    pub moves: bool,
    /// Rows, or columns, that have to hold the same: only that shows that they are still those.
    /// Where they begin and end.
    pub kept: Vec<(i64, bool, (u32, u32))>,
    /// Columns whose first cell has to be the same, which is mostly what they are called. The
    /// others below it can change without making it another column.
    pub heads: Vec<(i64, u32)>,
    /// Cells that a number goes into, and the format that it was read with if anybody says so.
    pub numbers: Vec<(i64, u32, u32, Option<String>)>,
    /// Looks that are replaced, where, and which part of them.
    pub looks: Vec<(i64, Area, CellFormat)>,
    /// The widths of columns, or the heights of rows, that are replaced.
    /// With the new one, in pixels.
    pub sizes: Vec<(i64, bool, (u32, u32), u32)>,
    /// Cells and what was seen in them.
    pub seen: Vec<(i64, u32, u32, CellContent)>,
    /// Rows and columns that a step names.
    pub rows: Vec<(i64, u32)>,
    pub columns: Vec<(i64, u32)>,
    /// Only the first cell of each may hold something: Google drops the rest. Those that this
    /// edit has emptied before, by row and column, are out of the question.
    pub merged: Vec<Merge>,
    /// Rows and columns that go, with everything in them.
    pub gone_rows: Vec<(i64, u32)>,
    pub gone_columns: Vec<(i64, u32)>,
    /// Whole sheets that go.
    pub gone_sheets: Vec<i64>,
}

pub(super) struct Plan {
    sheets: Vec<Sheet>,
    /// What each sheet was called where the person looked, by its number. None if the server
    /// doesn't know any more.
    known: Option<Arc<Tabs>>,
    /// What this edit has put into cells already, by their place before it.
    set: HashMap<(i64, u32, u32), CellContent>,
    /// Where it has given numbers another format, and which.
    formatted: Vec<(i64, Area, String)>,
    /// For the IDs of new sheets.
    seed: u32,
    pub requests: Vec<Value>,
    pub needs: Needs,
    written: Vec<Written>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Line {
    Rows,
    Columns,
}

fn color(text: &str) -> Result<Value, Refusal> {
    let (6, Ok(number)) = (text.len(), u32::from_str_radix(text, 16)) else {
        return no("a colour has six hexadecimal digits");
    };
    let part = |shift: u32| f64::from((number >> shift) & 0xff) / 255.0;
    Ok(json!({"rgbColor": {"red": part(16), "green": part(8), "blue": part(0)}}))
}

/// Google asks for the kind of a pattern too.
fn kind(pattern: &str) -> &'static str {
    let (mut plain, mut quoted, mut skip) = (String::new(), false, false);
    for c in pattern.chars() {
        match c {
            _ if skip => skip = false,
            '\\' => skip = true,
            '"' => quoted = !quoted,
            c if !quoted => plain.push(c.to_ascii_lowercase()),
            _ => {}
        }
    }
    let has = |letters: &[char]| plain.contains(letters);
    if plain.contains('@') {
        "TEXT"
    } else if has(&['y', 'd']) && has(&['h', 's']) {
        "DATE_TIME"
    } else if has(&['y', 'd']) {
        "DATE"
    } else if has(&['h', 's']) {
        "TIME"
    } else if plain.contains('%') {
        "PERCENT"
    } else if plain.contains("e+") || plain.contains("e-") {
        "SCIENTIFIC"
    } else {
        "NUMBER"
    }
}

/// What one part of a format makes of a number.
#[derive(Debug, Default, PartialEq, Eq)]
struct Meaning {
    kind: &'static str,
    /// The signs around it, such as its money, and for which numbers the part is if it says so.
    signs: String,
    /// So many times a thousand is left out: `#,##0,` shows 20,000 as 20.
    scaled: usize,
    /// So many times it is shown as parts of a hundred.
    percent: usize,
}

/// The commas of a format, which mean two things: between digits they part thousands, and behind them
/// each leaves one thousand out.
#[derive(Default)]
struct Commas {
    /// Since the last digit.
    open: usize,
    scaled: usize,
    has_digits: bool,
    has_point: bool,
}

impl Commas {
    fn take(&mut self, letter: char) {
        match letter {
            ',' => self.open += usize::from(self.has_digits),
            '.' => {
                self.scaled += std::mem::take(&mut self.open);
                self.has_point = true;
            }
            _ => {
                let open = std::mem::take(&mut self.open);
                self.scaled += if self.has_point { open } else { 0 };
                self.has_digits = true;
            }
        }
    }
}

fn part(plain: &str, signs: &str, commas: &Commas) -> Meaning {
    Meaning {
        kind: kind(plain),
        signs: signs.chars().filter(|own| !own.is_whitespace()).collect(),
        scaled: commas.scaled + commas.open,
        percent: plain.matches('%').count(),
    }
}

/// What a format makes of a number, part by part. Google can write the same format in other letters.
fn meaning(pattern: &str) -> Vec<Meaning> {
    let (mut parts, mut plain, mut signs) = (Vec::new(), String::new(), String::new());
    let mut commas = Commas::default();
    let mut letters = pattern.chars();
    while let Some(letter) = letters.next() {
        match letter {
            '\\' => signs.extend(letters.next()),
            '"' => signs.extend(letters.by_ref().take_while(|own| *own != '"')),
            // `[$€-407]` is a currency, and `[Red]` a colour.
            '[' => {
                let inside: String = letters.by_ref().take_while(|own| *own != ']').collect();
                if let Some(money) = inside.strip_prefix('$') {
                    signs.push_str(money.split('-').next().unwrap_or_default());
                } else if inside.starts_with(['<', '>', '=']) {
                    // Another limit shows other numbers in this way.
                    signs.push_str(&inside);
                }
            }
            ';' => {
                parts.push(part(&plain, &signs, &commas));
                (plain, signs, commas) = (String::new(), String::new(), Commas::default());
            }
            '0'..='9' | '#' | '?' | '.' | ',' => commas.take(letter),
            // As much room as the next letter takes, or that one again and again.
            '_' | '*' => {
                letters.next();
            }
            letter if letter.is_whitespace() => {}
            // Money can stand there without quotes.
            letter if !letter.is_ascii() || letter == '$' => signs.push(letter),
            letter => plain.push(letter),
        }
    }
    parts.push(part(&plain, &signs, &commas));
    parts
}

/// Whether a number is the same in both formats: as much, and of the same money, percentage or day.
pub(super) fn means_same(one: &str, other: &str) -> bool {
    one == other || meaning(one) == meaning(other)
}

fn format_json(format: &CellFormat) -> Result<(Value, String), Refusal> {
    let (mut whole, mut text, mut fields) = (Map::new(), Map::new(), Vec::new());
    if let Some(pattern) = &format.number {
        if pattern.len() > 500 {
            return no("that isn't a format of numbers");
        }
        // Named without a value it goes back to the default.
        if !matches!(pattern.as_str(), "" | "General") {
            let number = json!({"type": kind(pattern), "pattern": pattern});
            whole.insert("numberFormat".into(), number);
        }
        fields.push("numberFormat");
    }
    if let Some(fill) = &format.fill {
        if !fill.is_empty() {
            whole.insert("backgroundColorStyle".into(), color(fill)?);
        }
        fields.push("backgroundColorStyle");
    }
    if let Some(align) = format.align {
        let name = match align {
            Horizontal::General => None,
            Horizontal::Left => Some("LEFT"),
            Horizontal::Center => Some("CENTER"),
            Horizontal::Right => Some("RIGHT"),
        };
        if let Some(name) = name {
            whole.insert("horizontalAlignment".into(), name.into());
        }
        fields.push("horizontalAlignment");
    }
    if let Some(wrap) = format.wrap {
        let name = if wrap { "WRAP" } else { "OVERFLOW_CELL" };
        whole.insert("wrapStrategy".into(), name.into());
        fields.push("wrapStrategy");
    }
    for (name, field, value) in [
        ("bold", "textFormat.bold", format.bold),
        ("italic", "textFormat.italic", format.italic),
        ("underline", "textFormat.underline", format.underline),
        ("strikethrough", "textFormat.strikethrough", format.strike),
    ] {
        if let Some(value) = value {
            text.insert(name.into(), value.into());
            fields.push(field);
        }
    }
    if let Some(size) = format.size {
        if !(1.0..=400.0).contains(&size) || size.fract() != 0.0 {
            return no("Google Sheets has letters of 1 to 400 whole points");
        }
        text.insert("fontSize".into(), (size as u32).into());
        fields.push("textFormat.fontSize");
    }
    if let Some(name) = &format.color {
        text.insert("foregroundColorStyle".into(), color(name)?);
        fields.push("textFormat.foregroundColorStyle");
    }
    if let Some(font) = &format.font {
        if font.is_empty() || font.len() > 100 || font.chars().any(char::is_control) {
            return no("that isn't the name of a font");
        }
        text.insert("fontFamily".into(), font.as_str().into());
        fields.push("textFormat.fontFamily");
    }
    if !text.is_empty() {
        whole.insert("textFormat".into(), text.into());
    }
    let fields: Vec<String> = fields
        .iter()
        .map(|field| format!("userEnteredFormat.{field}"))
        .collect();
    Ok((Value::Object(whole), fields.join(",")))
}

/// Exactly what was typed, never read again as a date or a formula: what the API calls RAW.
fn value(content: &CellContent) -> Result<Value, Refusal> {
    Ok(match content {
        CellContent::Empty => json!({}),
        CellContent::Number(number) if !number.is_finite() => return no("that is no number"),
        CellContent::Number(number) => json!({"userEnteredValue": {"numberValue": number}}),
        CellContent::Bool(value) => json!({"userEnteredValue": {"boolValue": value}}),
        CellContent::Text(text) | CellContent::Formula(text)
            if text.encode_utf16().count() >= LETTERS =>
        {
            return no("a cell in Google Sheets holds at most 50,000 letters");
        }
        CellContent::Text(text) => json!({"userEnteredValue": {"stringValue": text}}),
        CellContent::Formula(text) if text.trim().is_empty() => return no("the formula is empty"),
        CellContent::Formula(text) => {
            json!({"userEnteredValue": {"formulaValue": format!("={text}")}})
        }
        CellContent::Unreadable | CellContent::Error(_) => {
            return no("that can't be put into a cell");
        }
    })
}

fn name(text: &str) -> Result<&str, Refusal> {
    let fine = !text.trim().is_empty() && text.chars().count() <= 100;
    match fine && !text.chars().any(char::is_control) {
        true => Ok(text),
        false => no("that can't be the name of a sheet"),
    }
}

impl Plan {
    /// `mark` is this edit's own number and value. Google refuses the whole request if
    /// there is something with the same number already. `known` is what the person saw.
    pub fn new(book: &Book, mark: (i64, &str), stale: &[i64], known: Option<Arc<Tabs>>) -> Self {
        let mut requests: Vec<Value> = stale
            .iter()
            .map(|id| {
                let lookup = json!({"developerMetadataLookup": {"metadataId": id}});
                json!({"deleteDeveloperMetadata": {"dataFilter": lookup}})
            })
            .collect();
        let made = json!({
            "metadataId": mark.0,
            "metadataKey": super::grid::KEY,
            "metadataValue": mark.1,
            "location": {"spreadsheet": true},
            // Nobody but this server's program at Google sees it.
            "visibility": "PROJECT",
        });
        requests.push(json!({"createDeveloperMetadata": {"developerMetadata": made}}));
        let sheets = book.sheets.iter().map(|info| Sheet {
            info: info.clone(),
            was: info.title.clone(),
            old: true,
            rows: Vec::new(),
            columns: Vec::new(),
        });
        Self {
            sheets: sheets.collect(),
            known,
            set: HashMap::new(),
            formatted: Vec::new(),
            seed: u32::try_from(mark.0).unwrap_or(1),
            requests,
            needs: Needs::default(),
            written: Vec::new(),
        }
    }

    fn ask(&mut self, name: &str, request: Value) {
        self.requests.push(json!({ name: request }));
    }

    fn called(&self, title: &str) -> Option<usize> {
        self.sheets.iter().position(|it| it.info.title == title)
    }

    /// The sheet that the person saw by this name. Another one can have it by now.
    fn at(&self, title: &str) -> Result<usize, Refusal> {
        let same = |sheet: &Sheet| match &self.known {
            Some(known) if sheet.old => {
                let seen = known.get(&sheet.info.id);
                seen.is_some_and(|seen| seen.name == sheet.was)
            }
            _ => true,
        };
        let found = self.called(title).filter(|at| same(&self.sheets[*at]));
        // It was there when the person saw it.
        found.ok_or(Refusal::Moved(
            "somebody renamed or removed that sheet".into(),
        ))
    }

    fn grid(&mut self, title: &str) -> Result<usize, Refusal> {
        let at = self.at(title)?;
        match self.sheets[at].info.grid {
            true => Ok(at),
            false => no("that sheet is a chart"),
        }
    }

    /// Everything that a step names has to be where the person saw it.
    fn need(&mut self, at: usize, area: &Area) {
        let sheet = &self.sheets[at];
        if !sheet.old {
            return;
        }
        for row in [area.top, area.bottom - 1] {
            if let Some(row) = before(&sheet.rows, row) {
                self.needs.rows.push((sheet.info.id, row));
            }
        }
        for column in [area.left, area.right - 1] {
            if let Some(column) = before(&sheet.columns, column) {
                self.needs.columns.push((sheet.info.id, column));
            }
        }
    }

    fn area(&mut self, at: usize, area: Area) -> Result<Value, Refusal> {
        let info = &self.sheets[at].info;
        if area.bottom > info.rows || area.right > info.columns {
            return no("the sheet ends before that place. Add rows or columns first");
        }
        let id = info.id;
        self.need(at, &area);
        Ok(
            json!({"sheetId": id, "startRowIndex": area.top, "endRowIndex": area.bottom,
            "startColumnIndex": area.left, "endColumnIndex": area.right}),
        )
    }

    /// The number of a sheet whose places are still those that the person saw. None for one that
    /// this edit has made. Where it has moved rows or columns, only the very version will do.
    fn steady(&mut self, at: usize) -> Option<i64> {
        let sheet = &self.sheets[at];
        if !sheet.old {
            return None;
        }
        let stays = sheet.rows.is_empty() && sheet.columns.is_empty();
        self.needs.exact |= !stays;
        stays.then_some(sheet.info.id)
    }

    pub fn step(&mut self, edit: &SheetEdit) -> Result<(), Refusal> {
        // Each of the others says in its place what has to be as it was.
        let is_told = matches!(
            edit,
            SheetEdit::Set { .. }
                | SheetEdit::FormatCells { .. }
                | SheetEdit::SetColumnWidth { .. }
                | SheetEdit::SetRowHeight { .. }
        );
        self.needs.exact |= !is_told;
        self.needs.moves |= !is_told;
        match edit {
            SheetEdit::Set {
                sheet,
                cell,
                seen,
                content,
                number,
            } => {
                self.set(sheet, cell, seen, content)?;
                self.read_with(sheet, cell, content, number.as_ref())
            }
            SheetEdit::FormatCells {
                sheet,
                range,
                format,
            } => {
                let at = self.grid(sheet)?;
                let (cell, fields) = format_json(format)?;
                let whole = area(range)?;
                let range = self.area(at, whole)?;
                if let Some(id) = self.steady(at) {
                    self.needs.kept.push((id, false, (whole.top, whole.bottom)));
                    self.needs.looks.push((id, whole, format.clone()));
                }
                if let Some(number) = &format.number {
                    let id = self.sheets[at].info.id;
                    let is_in = |cell: &&mut Written| {
                        cell.sheet == id && whole.holds(cell.row, cell.column)
                    };
                    for cell in self.written.iter_mut().filter(is_in) {
                        (cell.number, cell.formatted) = (Some(number.clone()), true);
                    }
                    self.formatted.push((id, whole, number.clone()));
                }
                if !fields.is_empty() {
                    let cell = json!({"userEnteredFormat": cell});
                    let request = json!({"range": range, "cell": cell, "fields": fields});
                    self.ask("repeatCell", request);
                }
                Ok(())
            }
            SheetEdit::SetColumnWidth {
                sheet,
                columns,
                width,
            } => {
                let pixels = width.map(|width| width * 7.0 + 5.0);
                self.size(sheet, Line::Columns, span(columns, true)?, pixels)
            }
            SheetEdit::SetRowHeight {
                sheet,
                rows,
                height,
            } => {
                let pixels = height.map(|height| height / 0.75);
                self.size(sheet, Line::Rows, span(rows, false)?, pixels)
            }
            SheetEdit::InsertRows { sheet, rows } => {
                self.lines(sheet, Line::Rows, span(rows, false)?, true)
            }
            SheetEdit::RemoveRows { sheet, rows } => {
                self.lines(sheet, Line::Rows, span(rows, false)?, false)
            }
            SheetEdit::InsertColumns { sheet, columns } => {
                self.lines(sheet, Line::Columns, span(columns, true)?, true)
            }
            SheetEdit::RemoveColumns { sheet, columns } => {
                self.lines(sheet, Line::Columns, span(columns, true)?, false)
            }
            SheetEdit::MergeCells { sheet, range } => self.merge(sheet, area(range)?),
            SheetEdit::UnmergeCells { sheet, range } => {
                let at = self.grid(sheet)?;
                let range = self.area(at, area(range)?)?;
                self.ask("unmergeCells", json!({"range": range}));
                Ok(())
            }
            SheetEdit::AddSheet { name, at } => self.add(name, *at),
            SheetEdit::RenameSheet { sheet, name: new } => {
                let new = name(new)?;
                let at = self.at(sheet)?;
                if sheet != new && self.called(new).is_some() {
                    return no("another sheet has that name");
                }
                self.sheets[at].info.title = new.to_owned();
                let id = self.sheets[at].info.id;
                let properties = json!({"sheetId": id, "title": new});
                let request = json!({"properties": properties, "fields": "title"});
                self.ask("updateSheetProperties", request);
                Ok(())
            }
            SheetEdit::MoveSheet { sheet, to } => {
                let at = self.at(sheet)?;
                if *to >= self.sheets.len() {
                    return no("there are fewer sheets");
                }
                let moved = self.sheets.remove(at);
                let id = moved.info.id;
                self.sheets.insert(*to, moved);
                // Google counts as if it were still where it was.
                let index = if *to > at { to + 1 } else { *to };
                let properties = json!({"sheetId": id, "index": index});
                let request = json!({"properties": properties, "fields": "index"});
                self.ask("updateSheetProperties", request);
                Ok(())
            }
            SheetEdit::RemoveSheet { sheet } => {
                let at = self.at(sheet)?;
                let others = self.sheets.iter().enumerate();
                let mut others = others.filter(|(other, _)| *other != at);
                if !others.any(|(_, other)| !other.info.hidden) {
                    return no("one sheet has to stay");
                }
                let gone = self.sheets.remove(at);
                if gone.old {
                    self.needs.gone_sheets.push(gone.info.id);
                }
                self.written.retain(|cell| cell.sheet != gone.info.id);
                self.ask("deleteSheet", json!({"sheetId": gone.info.id}));
                Ok(())
            }
        }
    }

    fn set(
        &mut self,
        sheet: &str,
        place: &str,
        seen: &CellContent,
        content: &CellContent,
    ) -> Result<(), Refusal> {
        let at = self.grid(sheet)?;
        let (row, column) = cell(place)?;
        let whole = Area {
            top: row,
            left: column,
            bottom: row + 1,
            right: column + 1,
        };
        self.area(at, whole)?;
        let covered = self.sheets[at].info.merges.iter();
        let mut covered = covered.filter(|merge| merge.holds(row, column));
        if covered.any(|merge| (merge.top, merge.left) != (row, column)) {
            return no("another cell covers that one");
        }
        let held = value(content)?;
        let sheet = &self.sheets[at];
        let id = sheet.info.id;
        let old = before(&sheet.rows, row).zip(before(&sheet.columns, column));
        match old.filter(|_| sheet.old) {
            Some((row, column)) => {
                let key = (id, row, column);
                match self.set.insert(key, content.clone()) {
                    None => self.needs.seen.push((id, row, column, seen.clone())),
                    // By an earlier step of this very edit.
                    Some(known) if known == *seen => {}
                    Some(_) => return no("the cell holds something else by then"),
                }
            }
            // Nobody has seen anything in it yet.
            None if self.cell_is(id, row, column, seen) => {}
            None => return no("the cell holds something else by then"),
        }
        let same = |cell: &Written| (cell.sheet, cell.row, cell.column) == (id, row, column);
        self.written.retain(|cell| !same(cell));
        self.written.push(Written {
            sheet: id,
            row,
            column,
            content: content.clone(),
            number: None,
            formatted: false,
        });
        let start = json!({"sheetId": id, "rowIndex": row, "columnIndex": column});
        let request = json!({"start": start, "rows": [{"values": [held]}],
            "fields": "userEnteredValue"});
        self.ask("updateCells", request);
        Ok(())
    }

    /// What else has to be as it was for what somebody put into a cell: a formula reads other
    /// cells, and what a number means depends on how the cell shows it.
    fn read_with(
        &mut self,
        sheet: &str,
        place: &str,
        content: &CellContent,
        number: Option<&String>,
    ) -> Result<(), Refusal> {
        let at = self.grid(sheet)?;
        let (row, column) = cell(place)?;
        self.needs.exact |= matches!(content, CellContent::Formula(_));
        // The one that was just set.
        if let Some(cell) = self.written.last_mut() {
            cell.number = number.cloned();
        }
        let Some(id) = self.steady(at) else {
            return Ok(());
        };
        self.needs.kept.push((id, false, (row, row + 1)));
        self.needs.heads.push((id, column));
        let mut given = self.formatted.iter().rev();
        let given = given.find(|(sheet, area, _)| *sheet == id && area.holds(row, column));
        if let (Some((.., given)), Some(cell)) = (given, self.written.last_mut()) {
            (cell.number, cell.formatted) = (Some(given.clone()), true);
        } else if number.is_some() || matches!(content, CellContent::Number(_)) {
            self.needs.numbers.push((id, row, column, number.cloned()));
        }
        Ok(())
    }

    fn cell_is(&self, sheet: i64, row: u32, column: u32, seen: &CellContent) -> bool {
        let here = |cell: &&Written| (cell.sheet, cell.row, cell.column) == (sheet, row, column);
        let known = self.written.iter().find(here).map(|cell| &cell.content);
        *seen == *known.unwrap_or(&CellContent::Empty)
    }

    fn range(&self, at: usize, line: Line, (from, to): (u32, u32)) -> Value {
        let name = match line {
            Line::Rows => "ROWS",
            Line::Columns => "COLUMNS",
        };
        json!({"sheetId": self.sheets[at].info.id, "dimension": name,
            "startIndex": from, "endIndex": to})
    }

    /// The whole of some rows or columns.
    fn strip(&self, at: usize, line: Line, (from, to): (u32, u32)) -> Area {
        let info = &self.sheets[at].info;
        match line {
            Line::Rows => Area {
                top: from,
                bottom: to,
                left: 0,
                right: info.columns,
            },
            Line::Columns => Area {
                top: 0,
                bottom: info.rows,
                left: from,
                right: to,
            },
        }
    }

    fn size(
        &mut self,
        sheet: &str,
        line: Line,
        which: (u32, u32),
        pixels: Option<f64>,
    ) -> Result<(), Refusal> {
        let at = self.grid(sheet)?;
        let usual = match line {
            Line::Rows => USUAL.1,
            Line::Columns => USUAL.0,
        };
        let pixels = pixels.unwrap_or(f64::from(usual)).round();
        if !(2.0..=2000.0).contains(&pixels) {
            return no("that is too narrow or too wide");
        }
        self.area(at, self.strip(at, line, which))?;
        if let Some(id) = self.steady(at) {
            let columns = line == Line::Columns;
            self.needs.kept.push((id, columns, which));
            self.needs.sizes.push((id, columns, which, pixels as u32));
        }
        let range = self.range(at, line, which);
        let properties = json!({"pixelSize": pixels as u32});
        let request = json!({"range": range, "properties": properties, "fields": "pixelSize"});
        self.ask("updateDimensionProperties", request);
        Ok(())
    }

    fn lines(
        &mut self,
        sheet: &str,
        line: Line,
        (from, to): (u32, u32),
        add: bool,
    ) -> Result<(), Refusal> {
        let at = self.grid(sheet)?;
        let count = to - from;
        let info = &self.sheets[at].info;
        let there = match line {
            Line::Rows => info.rows,
            Line::Columns => info.columns,
        };
        if add {
            if from > there || count > MORE {
                return no(PLACE);
            }
            // The one in front of which they go, or the last one.
            let beside = from.min(there.saturating_sub(1));
            let beside = self.strip(at, line, (beside, beside + 1));
            self.need(at, &beside);
            let range = self.range(at, line, (from, to));
            let request = json!({"range": range, "inheritFromBefore": from > 0});
            self.ask("insertDimension", request);
        } else {
            if to > there {
                return no(PLACE);
            }
            if count == there {
                return no("one row and one column have to stay");
            }
            let gone = self.strip(at, line, (from, to));
            self.need(at, &gone);
            let sheet = &self.sheets[at];
            let (shifts, list) = match line {
                Line::Rows => (&sheet.rows, &mut self.needs.gone_rows),
                Line::Columns => (&sheet.columns, &mut self.needs.gone_columns),
            };
            // Nobody has seen anything in those that this edit has added.
            let old = (from..to).filter_map(|line| before(shifts, line));
            list.extend(old.filter(|_| sheet.old).map(|line| (sheet.info.id, line)));
            let range = self.range(at, line, (from, to));
            self.ask("deleteDimension", json!({"range": range}));
        }
        let id = self.sheets[at].info.id;
        // Cells that this edit has set move along, or go.
        self.written.retain_mut(|cell| {
            let place = match line {
                Line::Rows => &mut cell.row,
                Line::Columns => &mut cell.column,
            };
            if cell.sheet != id || *place < from {
                return true;
            }
            if add {
                *place += count;
                return true;
            }
            if *place < to {
                return false;
            }
            *place -= count;
            true
        });
        let sheet = &mut self.sheets[at];
        let shift = Shift {
            at: from,
            count,
            added: add,
        };
        let new = if add { there + count } else { there - count };
        match line {
            Line::Rows => {
                sheet.info.rows = new;
                sheet.rows.push(shift);
            }
            Line::Columns => {
                sheet.info.columns = new;
                sheet.columns.push(shift);
            }
        }
        // Where merged cells are now, Google knows. Nothing else is said about them.
        sheet.info.merges.clear();
        Ok(())
    }

    fn merge(&mut self, sheet: &str, area: Area) -> Result<(), Refusal> {
        let at = self.grid(sheet)?;
        if !(2..=MERGED).contains(&area.cells()) {
            return no("2 to 10,000 cells can become one");
        }
        let range = self.area(at, area)?;
        let sheet = &self.sheets[at];
        if sheet.old && !(sheet.rows.is_empty() && sheet.columns.is_empty()) {
            return no("merge cells before or after rows and columns move, not in between");
        }
        let id = sheet.info.id;
        let first = (area.top, area.left);
        let mut inside = self.written.iter().filter(|cell| cell.sheet == id);
        if inside.any(|cell| {
            area.holds(cell.row, cell.column)
                && (cell.row, cell.column) != first
                && cell.content != CellContent::Empty
        }) {
            return no("only the first of merged cells keeps what it holds. Empty the others");
        }
        if sheet.old {
            let own = self.written.iter().filter(|cell| cell.sheet == id);
            let emptied = own.map(|cell| (cell.row, cell.column)).collect();
            self.needs.merged.push((id, area, emptied));
        }
        self.sheets[at].info.merges.push(area);
        let request = json!({"range": range, "mergeType": "MERGE_ALL"});
        self.ask("mergeCells", request);
        Ok(())
    }

    fn add(&mut self, title: &str, to: usize) -> Result<(), Refusal> {
        let title = name(title)?;
        if self.called(title).is_some() {
            return no("another sheet has that name");
        }
        if to > self.sheets.len() {
            return no("there are fewer sheets");
        }
        // The same for a repeat of this edit, and no other sheet's.
        let mut id = i64::from(self.seed);
        while self.sheets.iter().any(|it| it.info.id == id) {
            id = (id + 1) % i64::from(i32::MAX);
        }
        let info = Info {
            id,
            title: title.to_owned(),
            hidden: false,
            grid: true,
            rows: 1000,
            columns: 26,
            frozen: (0, 0),
            merges: Vec::new(),
        };
        let grid = json!({"rowCount": info.rows, "columnCount": info.columns});
        let properties = json!({"sheetId": id, "title": title, "index": to,
            "gridProperties": grid});
        self.sheets.insert(
            to,
            Sheet {
                was: info.title.clone(),
                info,
                old: false,
                rows: Vec::new(),
                columns: Vec::new(),
            },
        );
        self.ask("addSheet", json!({"properties": properties}));
        Ok(())
    }

    /// The cells that this edit sets, and the name of the sheet that each is in afterwards.
    pub fn written(self) -> (Vec<Value>, Needs, Vec<(String, Written)>) {
        let title = |id: i64| {
            let sheet = self.sheets.iter().find(|it| it.info.id == id);
            sheet.map(|it| it.info.title.clone()).unwrap_or_default()
        };
        let written = self.written.into_iter();
        let written = written.map(|cell| (title(cell.sheet), cell)).collect();
        (self.requests, self.needs, written)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_is_found_again_through_what_moved_it() {
        let shift = |at, count, added| Shift { at, count, added };
        let all = [shift(2, 3, true), shift(0, 1, false)];
        // 0 1 | 2 3 4 new | 5... and then the first goes.
        let was: Vec<_> = (0..6).map(|line| before(&all, line)).collect();
        assert_eq!(was, [Some(1), None, None, None, Some(2), Some(3)]);
    }

    #[test]
    fn a_number_means_the_same_in_other_letters_and_not_in_another_currency() {
        for (one, other, same) in [
            ("\"€\"0", "[$€]0", true),
            ("0.00 \"€\"", "#,##0.00\\ [$€-407]", true),
            ("$#,##0", "\"$\"0", true),
            ("0%", "0.00%", true),
            ("yyyy-mm-dd", "dd.mm.yyyy", true),
            ("\"€\"0", "\"$\"0", false),
            ("\"€\"0", "General", false),
            ("0%", "0\"%\"", false),
            ("0", "0%", false),
            ("0", "yyyy-mm-dd", false),
            ("0;\"€\"0", "0;\"$\"0", false),
            // Council 9, 506 of seat 5: 20,000 euros that are shown as 20.
            ("\"€\"#,##0", "\"€\"#,##0,", false),
            ("\"€\"0", "[$€-407]0,", false),
            ("\"€\"#,##0,", "[$€-407]0,", true),
            ("0.0,,", "#,##0,,.00", true),
            ("0.0,", "0.0,,", false),
            ("#,##0.00", "0", true),
            ("0;0,", "0;0", false),
            ("0%", "0%%", false),
            ("[>999]0,;0", "[>99]0,;0", false),
            ("[>999]0,;0", "[>999]#,##0,;0.0", true),
            ("_-* #,##0.00_-", "0", true),
        ] {
            assert_eq!(means_same(one, other), same, "{one} {other}");
        }
    }

    #[test]
    fn a_pattern_has_a_kind() {
        for (pattern, expected) in [
            ("0.00", "NUMBER"),
            ("#,##0 \"days\"", "NUMBER"),
            ("0%", "PERCENT"),
            ("yyyy-mm-dd", "DATE"),
            ("hh:mm:ss", "TIME"),
            ("dd.mm.yy hh:mm", "DATE_TIME"),
            ("0.0E+00", "SCIENTIFIC"),
            ("@", "TEXT"),
            ("0 \\d", "NUMBER"),
        ] {
            assert_eq!(kind(pattern), expected, "{pattern}");
        }
    }
}
