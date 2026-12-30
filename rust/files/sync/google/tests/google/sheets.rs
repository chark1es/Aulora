//! The Sheets API, as its reference describes it: no revisions, whoever writes last wins,
//! and a request is made as a whole or not at all. What a formula gives is made up.

use super::{Answer, Asked, Refusal, State, answer, fields::masked, refuse, routes::only};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default)]
pub struct Cell {
    pub value: Value,
    pub format: Map<String, Value>,
    pub note: Option<&'static str>,
    /// The looks of parts of a text. A new value takes them away.
    pub runs: Option<Value>,
}

#[derive(Clone, Debug)]
pub struct Sheet {
    pub id: i64,
    pub title: String,
    pub hidden: bool,
    pub rows: usize,
    pub columns: usize,
    pub cells: BTreeMap<(usize, usize), Cell>,
    /// Top, bottom, left and right.
    pub merges: Vec<[usize; 4]>,
    row_sizes: BTreeMap<usize, u64>,
    column_sizes: BTreeMap<usize, u64>,
}

#[derive(Clone, Debug, Default)]
pub struct Book {
    pub sheets: Vec<Sheet>,
    /// Developer metadata by its ID, with key and value.
    pub metadata: BTreeMap<i64, (String, String)>,
    pub read_only: bool,
    /// What somebody else does right after the next change.
    pub after: Vec<Value>,
}

type Done<T = ()> = Result<T, String>;

fn bad<T>(why: impl Into<String>) -> Done<T> {
    Err(why.into())
}

fn fields<'a>(value: &'a Value, known: &[&str]) -> Done<&'a Map<String, Value>> {
    let map = value.as_object().ok_or("no object")?;
    match map.keys().find(|key| !known.contains(&key.as_str())) {
        Some(odd) => bad(format!("unknown field {odd}")),
        None => Ok(map),
    }
}

fn number(value: &Value, name: &str) -> Done<usize> {
    let found = value[name].as_u64().map(|n| n as usize);
    found.ok_or(format!("no {name}"))
}

/// Moves whatever has a place, as rows or columns come and go.
fn shifted(line: usize, at: usize, count: usize, add: bool) -> Option<usize> {
    match line {
        line if line < at => Some(line),
        line if add => Some(line + count),
        line if line < at + count => None,
        line => Some(line - count),
    }
}

impl Sheet {
    pub fn new(id: i64, title: &str, rows: usize, columns: usize) -> Self {
        Self {
            id,
            title: title.into(),
            hidden: false,
            rows,
            columns,
            cells: BTreeMap::new(),
            merges: Vec::new(),
            row_sizes: BTreeMap::new(),
            column_sizes: BTreeMap::new(),
        }
    }

    pub fn set(&mut self, row: usize, column: usize, value: Value) {
        let cell = self.cells.entry((row, column)).or_default();
        (cell.value, cell.runs) = (value, None);
    }

    fn area(&self, range: &Value) -> Done<[usize; 4]> {
        let or = |name: &str, usual: usize| range[name].as_u64().map_or(usual, |n| n as usize);
        let area = [
            or("startRowIndex", 0),
            or("endRowIndex", self.rows),
            or("startColumnIndex", 0),
            or("endColumnIndex", self.columns),
        ];
        let [top, bottom, left, right] = area;
        if top >= bottom || left >= right || bottom > self.rows || right > self.columns {
            return bad(format!("no such range: {range}"));
        }
        Ok(area)
    }

    fn lines(&mut self, rows: bool, at: usize, count: usize, add: bool) {
        let new = |line: usize| shifted(line, at, count, add);
        let cells = std::mem::take(&mut self.cells);
        let moved = cells.into_iter().filter_map(|((row, column), cell)| {
            let place = match rows {
                true => (new(row)?, column),
                false => (row, new(column)?),
            };
            Some((place, cell))
        });
        self.cells = moved.collect();
        let sizes = if rows {
            &mut self.row_sizes
        } else {
            &mut self.column_sizes
        };
        let old = std::mem::take(sizes).into_iter();
        *sizes = old
            .filter_map(|(at, size)| Some((new(at)?, size)))
            .collect();
        let total = if rows {
            &mut self.rows
        } else {
            &mut self.columns
        };
        *total = if add { *total + count } else { *total - count };
        let merges = std::mem::take(&mut self.merges).into_iter();
        let moved = merges.filter_map(|[top, bottom, left, right]| {
            let (from, to) = if rows { (top, bottom) } else { (left, right) };
            let first = (from..to).find_map(new)?;
            let last = (from..to).rev().find_map(new)?;
            Some(match rows {
                true => [first, last + 1, left, right],
                false => [top, bottom, first, last + 1],
            })
        });
        self.merges = moved.collect();
    }
}

impl Book {
    fn sheet(&mut self, id: &Value) -> Done<&mut Sheet> {
        let id = id.as_i64().unwrap_or(0);
        let sheet = self.sheets.iter_mut().find(|sheet| sheet.id == id);
        sheet.ok_or(format!("no sheet {id}"))
    }

    pub fn change(&mut self, body: &Value) -> Done<Vec<Value>> {
        fields(body, &["requests"])?;
        let requests = body["requests"].as_array().ok_or("no requests")?;
        if requests.is_empty() {
            return bad("no requests");
        }
        let mut made = self.clone();
        for request in requests {
            made.one(request)?;
        }
        *self = made;
        Ok(vec![json!({}); requests.len()])
    }

    fn one(&mut self, request: &Value) -> Done {
        let map = request.as_object().ok_or("no request")?;
        let (1, Some((name, body))) = (map.len(), map.iter().next()) else {
            return bad("a request has one kind");
        };
        match name.as_str() {
            "createDeveloperMetadata" => {
                fields(body, &["developerMetadata"])?;
                let made = &body["developerMetadata"];
                let known = [
                    "metadataId",
                    "metadataKey",
                    "metadataValue",
                    "location",
                    "visibility",
                ];
                fields(made, &known)?;
                let id = made["metadataId"]
                    .as_i64()
                    .filter(|id| *id > 0)
                    .ok_or("no ID")?;
                if made["location"] != json!({"spreadsheet": true}) {
                    return bad("a location that isn't used here");
                }
                if !["PROJECT", "DOCUMENT"].contains(&made["visibility"].as_str().unwrap_or("")) {
                    return bad("no visibility");
                }
                if self.metadata.contains_key(&id) {
                    return bad("the ID is taken");
                }
                let text = |name: &str| made[name].as_str().unwrap_or_default().to_owned();
                let made = (text("metadataKey"), text("metadataValue"));
                self.metadata.insert(id, made);
            }
            "deleteDeveloperMetadata" => {
                fields(body, &["dataFilter"])?;
                let lookup = &body["dataFilter"]["developerMetadataLookup"];
                let id = fields(lookup, &["metadataId"])?["metadataId"].as_i64();
                self.metadata.remove(&id.ok_or("no ID")?);
            }
            "updateCells" => {
                fields(body, &["start", "rows", "fields"])?;
                if body["fields"] != "userEnteredValue" {
                    return bad("only values are set like this here");
                }
                let start = &body["start"];
                let (row, column) = (number(start, "rowIndex")?, number(start, "columnIndex")?);
                let sheet = self.sheet(&start["sheetId"])?;
                for (down, line) in body["rows"].as_array().ok_or("no rows")?.iter().enumerate() {
                    let values = line["values"].as_array().ok_or("no values")?;
                    for (across, cell) in values.iter().enumerate() {
                        fields(cell, &["userEnteredValue"])?;
                        let (row, column) = (row + down, column + across);
                        if row >= sheet.rows || column >= sheet.columns {
                            return bad("past the end of the sheet");
                        }
                        let value = &cell["userEnteredValue"];
                        if !value.is_null() {
                            let known = ["numberValue", "stringValue", "boolValue", "formulaValue"];
                            if fields(value, &known)?.len() != 1 {
                                return bad("a value is one thing");
                            }
                        }
                        sheet.set(row, column, value.clone());
                    }
                }
            }
            "repeatCell" => {
                fields(body, &["range", "cell", "fields"])?;
                let format = &fields(&body["cell"], &["userEnteredFormat"])?["userEnteredFormat"];
                let sheet = self.sheet(&body["range"]["sheetId"])?;
                let [top, bottom, left, right] = sheet.area(&body["range"])?;
                let names = body["fields"].as_str().ok_or("no fields")?;
                for row in top..bottom {
                    for column in left..right {
                        let cell = sheet.cells.entry((row, column)).or_default();
                        for name in names.split(',') {
                            let name = name.strip_prefix("userEnteredFormat.");
                            put(&mut cell.format, name.ok_or("another field")?, format);
                        }
                    }
                }
            }
            "insertDimension" | "deleteDimension" => {
                fields(body, &["range", "inheritFromBefore"])?;
                let range = &body["range"];
                fields(range, &["sheetId", "dimension", "startIndex", "endIndex"])?;
                let (from, to) = (number(range, "startIndex")?, number(range, "endIndex")?);
                let rows = range["dimension"] == "ROWS";
                let sheet = self.sheet(&range["sheetId"])?;
                let there = if rows { sheet.rows } else { sheet.columns };
                let add = name == "insertDimension";
                if add && body["inheritFromBefore"] == true && from == 0 {
                    return bad("nothing is before the first");
                }
                let fits = if add {
                    from <= there
                } else {
                    to <= there && to - from < there
                };
                if from >= to || !fits {
                    return bad("no such rows or columns");
                }
                sheet.lines(rows, from, to - from, add);
            }
            "updateDimensionProperties" => {
                fields(body, &["range", "properties", "fields"])?;
                let range = &body["range"];
                let (from, to) = (number(range, "startIndex")?, number(range, "endIndex")?);
                let size = body["properties"]["pixelSize"].as_u64().ok_or("no size")?;
                let rows = range["dimension"] == "ROWS";
                let sheet = self.sheet(&range["sheetId"])?;
                if body["fields"] != "pixelSize" || from >= to {
                    return bad("only sizes are set here");
                }
                let sizes = if rows {
                    &mut sheet.row_sizes
                } else {
                    &mut sheet.column_sizes
                };
                sizes.extend((from..to).map(|line| (line, size)));
            }
            "mergeCells" => {
                fields(body, &["range", "mergeType"])?;
                let sheet = self.sheet(&body["range"]["sheetId"])?;
                let area = sheet.area(&body["range"])?;
                let [top, bottom, left, right] = area;
                let touches = |it: &[usize; 4]| {
                    it[0] < bottom && top < it[1] && it[2] < right && left < it[3]
                };
                sheet.merges.retain(|it| !touches(it));
                // All but the first one are dropped, and nobody is told.
                sheet.cells.retain(|(row, column), _| {
                    let inside = (top..bottom).contains(row) && (left..right).contains(column);
                    !inside || (*row, *column) == (top, left)
                });
                sheet.merges.push(area);
            }
            "unmergeCells" => {
                fields(body, &["range"])?;
                let sheet = self.sheet(&body["range"]["sheetId"])?;
                let [top, bottom, left, right] = sheet.area(&body["range"])?;
                sheet.merges.retain(|it| {
                    !(it[0] >= top && it[1] <= bottom && it[2] >= left && it[3] <= right)
                });
            }
            "addSheet" => {
                let wanted = &body["properties"];
                fields(wanted, &["sheetId", "title", "index", "gridProperties"])?;
                let id = wanted["sheetId"].as_i64().ok_or("no ID")?;
                let title = wanted["title"].as_str().ok_or("no title")?;
                if self
                    .sheets
                    .iter()
                    .any(|it| it.id == id || it.title == title)
                {
                    return bad("there is such a sheet");
                }
                let index = number(wanted, "index")?;
                if index > self.sheets.len() {
                    return bad("no such place");
                }
                let grid = &wanted["gridProperties"];
                let (rows, columns) = (number(grid, "rowCount")?, number(grid, "columnCount")?);
                let sheet = Sheet::new(id, title, rows, columns);
                self.sheets.insert(index, sheet);
            }
            "deleteSheet" => {
                let id = self.sheet(&body["sheetId"])?.id;
                self.sheets.retain(|sheet| sheet.id != id);
                if self.sheets.is_empty() {
                    return bad("the last sheet");
                }
            }
            "updateSheetProperties" => {
                fields(body, &["properties", "fields"])?;
                let wanted = &body["properties"];
                let id = self.sheet(&wanted["sheetId"])?.id;
                let at = self.sheets.iter().position(|sheet| sheet.id == id).unwrap();
                match body["fields"].as_str() {
                    Some("title") => {
                        let title = wanted["title"].as_str().ok_or("no title")?;
                        if self
                            .sheets
                            .iter()
                            .any(|it| it.id != id && it.title == title)
                        {
                            return bad("there is such a sheet");
                        }
                        self.sheets[at].title = title.into();
                    }
                    Some("index") => {
                        // Counted as if it were still where it was.
                        let to = number(wanted, "index")?;
                        if to > self.sheets.len() {
                            return bad("no such place");
                        }
                        let sheet = self.sheets.remove(at);
                        self.sheets.insert(if to > at { to - 1 } else { to }, sheet);
                    }
                    other => return bad(format!("{other:?} isn't set here")),
                }
            }
            other => return bad(format!("unknown request {other}")),
        }
        Ok(())
    }

    fn sheet_json(&self, index: usize, asked: &[(String, [usize; 4])]) -> Value {
        let sheet = &self.sheets[index];
        let data: Vec<Value> = asked
            .iter()
            .filter(|(title, _)| *title == sheet.title)
            .map(|(_, area)| sheet.data(*area))
            .collect();
        let merges = sheet.merges.iter().map(|[top, bottom, left, right]| {
            json!({"sheetId": sheet.id, "startRowIndex": top, "endRowIndex": bottom,
                "startColumnIndex": left, "endColumnIndex": right})
        });
        let mut properties = json!({"sheetId": sheet.id, "title": sheet.title, "index": index,
            "sheetType": "GRID",
            "gridProperties": {"rowCount": sheet.rows, "columnCount": sheet.columns}});
        if sheet.hidden {
            properties["hidden"] = true.into();
        }
        json!({"properties": properties, "merges": merges.collect::<Vec<_>>(), "data": data})
    }
}

/// Copies one field of `from`, such as `textFormat.bold`, or takes it away.
fn put(to: &mut Map<String, Value>, name: &str, from: &Value) {
    let Some((outer, inner)) = name.split_once('.') else {
        match &from[name] {
            Value::Null => drop(to.remove(name)),
            value => drop(to.insert(name.into(), value.clone())),
        }
        return;
    };
    let there = to.entry(outer).or_insert_with(|| json!({}));
    if let Some(there) = there.as_object_mut() {
        put(there, inner, &from[outer]);
    }
}

impl Sheet {
    fn data(&self, [top, bottom, left, right]: [usize; 4]) -> Value {
        let cell = |row: usize, column: usize| {
            let Some(cell) = self.cells.get(&(row, column)) else {
                return json!({});
            };
            let mut made = json!({"userEnteredFormat": cell.format});
            if let Some(note) = cell.note {
                made["note"] = note.into();
            }
            if let Some(runs) = &cell.runs {
                made["textFormatRuns"] = runs.clone();
            }
            if !cell.value.is_null() {
                made["userEnteredValue"] = cell.value.clone();
                let formula = cell.value["formulaValue"].as_str();
                made["effectiveValue"] = match formula {
                    Some(text) if text.contains("NA()") => {
                        json!({"errorValue": {"type": "N_A", "message": "synthetic"}})
                    }
                    Some(text) => json!({"numberValue": text.len()}),
                    None => cell.value.clone(),
                };
            }
            made
        };
        // Google leaves out what follows the last cell that holds something.
        let last = self
            .cells
            .keys()
            .filter(|(row, _)| (top..bottom).contains(row));
        let last = last.map(|(row, _)| row + 1).max().unwrap_or(top);
        let rows: Vec<Value> = (top..last)
            .map(|row| {
                let values: Vec<Value> = (left..right).map(|column| cell(row, column)).collect();
                json!({"values": values})
            })
            .collect();
        let size = |sizes: &BTreeMap<usize, u64>, line: usize, usual: u64| json!({"pixelSize": sizes.get(&line).copied().unwrap_or(usual)});
        let columns = (left..right).map(|line| size(&self.column_sizes, line, 100));
        let lines = (top..bottom).map(|line| size(&self.row_sizes, line, 21));
        let mut data = json!({"rowData": rows, "columnMetadata": columns.collect::<Vec<_>>(),
            "rowMetadata": lines.collect::<Vec<_>>()});
        // A 0 is left out as well.
        for (name, at) in [("startRow", top), ("startColumn", left)] {
            if at > 0 {
                data[name] = at.into();
            }
        }
        data
    }
}

/// `'It''s'!B2:C5`.
fn place(text: &str) -> Option<(String, [usize; 4])> {
    let (title, range) = text.rsplit_once('!')?;
    let title = title
        .strip_prefix('\'')?
        .strip_suffix('\'')?
        .replace("''", "'");
    let (first, last) = range.split_once(':').unwrap_or((range, range));
    let corner = |text: &str| {
        let split = text.find(|c: char| c.is_ascii_digit())?;
        let column = text[..split]
            .bytes()
            .fold(0, |sum, b| sum * 26 + usize::from(b - b'A') + 1);
        Some((text[split..].parse::<usize>().ok()? - 1, column - 1))
    };
    let ((top, left), (bottom, right)) = (corner(first)?, corner(last)?);
    Some((title, [top, bottom + 1, left, right + 1]))
}

// --- The routes ---

fn book<'a>(state: &'a mut State, file: &str) -> Result<&'a mut Book, Refusal> {
    let there = state.files.get(file).is_some_and(|file| !file.trashed);
    let book = state.books.get_mut(file).filter(|_| there);
    book.ok_or_else(|| refuse(404, "notFound"))
}

pub fn get(state: &mut State, asked: &Asked, file: &str) -> Answer {
    only(state, asked, &["ranges", "fields"])?;
    let mask = asked.get("fields").unwrap_or("*").to_owned();
    let ranges = asked.all("ranges");
    let book = book(state, file)?;
    let mut wanted = Vec::new();
    for range in &ranges {
        let place = place(range).filter(|(title, area)| {
            let mut sheets = book.sheets.iter().filter(|sheet| sheet.title == *title);
            sheets.any(|sheet| area[1] <= sheet.rows && area[3] <= sheet.columns)
        });
        wanted.push(place.ok_or_else(|| refuse(400, "badRequest"))?);
    }
    let sheets = 0..book.sheets.len();
    let named = |index: &usize| {
        let title = &book.sheets[*index].title;
        wanted.is_empty() || wanted.iter().any(|(named, _)| named == title)
    };
    let sheets: Vec<Value> = sheets
        .filter(named)
        .map(|index| book.sheet_json(index, &wanted))
        .collect();
    let metadata = book.metadata.iter().map(
        |(id, (key, value))| json!({"metadataId": id, "metadataKey": key, "metadataValue": value}),
    );
    let body = json!({"spreadsheetId": file, "sheets": sheets,
        "developerMetadata": metadata.collect::<Vec<_>>()});
    Ok(answer(200, Some(masked(&body, &mask))))
}

pub fn update(state: &mut State, asked: &Asked, file: &str) -> Answer {
    only(state, asked, &[])?;
    let book = book(state, file)?;
    if book.read_only {
        return Err(refuse(403, "forbidden"));
    }
    match book.change(&asked.json()) {
        Ok(replies) => {
            let after = std::mem::take(&mut book.after);
            if !after.is_empty() {
                book.change(&json!({"requests": after})).unwrap();
            }
            state.touch(file);
            let body = json!({"spreadsheetId": file, "replies": replies});
            Ok(answer(200, Some(body)))
        }
        Err(why) => {
            state.refusals.push(why);
            Err(refuse(400, "badRequest"))
        }
    }
}
