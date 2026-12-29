//! The grid a CSV file's text holds. It keeps where each field stands, so that
//! setting one leaves every other byte alone. A value is only ever text: one
//! that starts with `=` is shown and stored, never worked out.

use crate::{Refusal, TextEdit};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug)]
pub struct CsvLimits {
    pub rows: usize,
    pub columns: usize,
    /// Fields in all rows together.
    pub fields: usize,
}

impl Default for CsvLimits {
    fn default() -> Self {
        Self {
            rows: 1_000_000,
            columns: 16_384,
            fields: 5_000_000,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Field {
    /// Without its quotes.
    pub value: String,
    /// Where it stands in the text, quotes included.
    pub start: usize,
    pub end: usize,
    pub quoted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Row {
    fields: Vec<Field>,
    /// The first byte after the row's ending.
    next: usize,
}

impl Row {
    fn start(&self) -> usize {
        self.fields[0].start
    }

    fn end(&self) -> usize {
        self.fields[self.fields.len() - 1].end
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Grid {
    pub delimiter: char,
    /// Where the first row starts: behind the line `sep=;`, if there is one.
    start: usize,
    rows: Vec<Row>,
}

/// Rows and columns count from zero.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "edit", rename_all = "snake_case")]
pub enum CsvEdit {
    /// Set a field that held `seen`. A field past the row's last holds "".
    Set {
        row: usize,
        column: usize,
        seen: String,
        value: String,
    },
    /// Put a row in front of row `row`, or after the last.
    InsertRow {
        row: usize,
        values: Vec<String>,
    },
    RemoveRow {
        row: usize,
    },
    /// Put an empty column in front of column `column`, or after a row's last.
    InsertColumn {
        column: usize,
    },
    RemoveColumn {
        column: usize,
    },
}

const DELIMITERS: [u8; 4] = *b",;\t|";
const BIG: Refusal = Refusal("the table is too large to show as a grid");
const UNCLEAR: Refusal = Refusal("after that the file would be read as a table with other columns");
const QUOTES: Refusal = Refusal("the table's quotes don't match, so it can only be edited as text");
/// Rows read to tell which delimiter a file uses.
const SAMPLE: usize = 20;

struct Reading<'a> {
    text: &'a str,
    delimiter: u8,
    at: usize,
}

impl Reading<'_> {
    fn byte(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn quoted(&mut self) -> Result<Field, Refusal> {
        let start = self.at;
        self.at += 1;
        let mut value = String::new();
        loop {
            let rest = &self.text[self.at..];
            let quote = rest.find('"').ok_or(QUOTES)?;
            value.push_str(&rest[..quote]);
            self.at += quote + 1;
            if self.byte() != Some(b'"') {
                break;
            }
            value.push('"');
            self.at += 1;
        }
        let ends = |b| b == self.delimiter || matches!(b, b'\r' | b'\n');
        if !self.byte().is_none_or(ends) {
            return Err(QUOTES);
        }
        Ok(Field {
            value,
            start,
            end: self.at,
            quoted: true,
        })
    }

    fn field(&mut self) -> Result<Field, Refusal> {
        if self.byte() == Some(b'"') {
            return self.quoted();
        }
        let start = self.at;
        let ends = [char::from(self.delimiter), '\r', '\n'];
        let rest = &self.text[start..];
        self.at += rest.find(ends).unwrap_or(rest.len());
        Ok(Field {
            value: self.text[start..self.at].to_owned(),
            start,
            end: self.at,
            quoted: false,
        })
    }

    fn row(&mut self, most: usize) -> Result<Row, Refusal> {
        let mut fields = vec![self.field()?];
        while self.byte() == Some(self.delimiter) {
            if fields.len() == most {
                return Err(BIG);
            }
            self.at += 1;
            fields.push(self.field()?);
        }
        if self.byte() == Some(b'\r') {
            self.at += 1;
        }
        if self.byte() == Some(b'\n') {
            self.at += 1;
        }
        Ok(Row {
            fields,
            next: self.at,
        })
    }
}

/// `sep=;` as the first line tells Excel which character parts the columns. It is no row: the
/// delimiter in it, and where the line after it starts.
fn told(text: &str) -> Option<(u8, usize)> {
    let end = text.find('\n')? + 1;
    let line = text[..end].trim_end_matches(['\r', '\n']);
    let (name, delimiter) = line.split_once('=')?;
    let delimiter = u8::try_from(delimiter.chars().next()?).ok()?;
    let alone = name.eq_ignore_ascii_case("sep") && line.len() == "sep=;".len();
    (alone && DELIMITERS.contains(&delimiter)).then_some((delimiter, end))
}

/// Rows of the text from `at` on.
fn read(
    text: &str,
    (delimiter, at): (u8, usize),
    most: usize,
    limits: &CsvLimits,
) -> Result<Vec<Row>, Refusal> {
    let mut reading = Reading {
        text,
        delimiter,
        at,
    };
    let (mut rows, mut fields) = (Vec::new(), 0);
    while reading.at < text.len() && rows.len() < most {
        let row = reading.row(limits.columns)?;
        fields += row.fields.len();
        if rows.len() == limits.rows || fields > limits.fields {
            return Err(BIG);
        }
        rows.push(row);
    }
    Ok(rows)
}

/// The delimiter that splits the first rows into the most columns, all rows
/// alike if any does that. One that cuts through a field in quotes, as `;` does in `a,"b;c"`,
/// only if no other fits.
fn delimiter(text: &str, limits: &CsvLimits) -> u8 {
    let judged = DELIMITERS.map(|delimiter| {
        let rows = read(text, (delimiter, 0), SAMPLE, limits).unwrap_or_default();
        let widths: Vec<usize> = rows.iter().map(|r| r.fields.len()).collect();
        let first = widths.first().copied().unwrap_or(0);
        let cut = |field: &Field| !field.quoted && field.value.contains('"');
        let whole = first > 1 && !rows.iter().flat_map(|row| &row.fields).any(cut);
        let even = first > 1 && widths.iter().all(|&w| w == first);
        (whole, even, first)
    });
    let (mut best, mut found) = ((false, false, 1), b',');
    for (judged, delimiter) in judged.into_iter().zip(DELIMITERS) {
        if judged > best {
            (best, found) = (judged, delimiter);
        }
    }
    found
}

impl Grid {
    /// Reads the text as a table. Without a delimiter it is the one that the file names, or the
    /// likeliest.
    pub fn read(text: &str, given: Option<char>, limits: CsvLimits) -> Result<Self, Refusal> {
        let given = given.map(|c| {
            let byte = u8::try_from(c).ok().filter(|b| DELIMITERS.contains(b));
            byte.ok_or(Refusal("that character can't separate columns"))
        });
        let told = told(text);
        let delimiter = match (given, told) {
            (Some(delimiter), _) => delimiter?,
            (None, Some((delimiter, _))) => delimiter,
            (None, None) => delimiter(text, &limits),
        };
        let start = told.map_or(0, |(_, start)| start);
        Ok(Self {
            delimiter: char::from(delimiter),
            start,
            rows: read(text, (delimiter, start), usize::MAX, &limits)?,
        })
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// The widest row's.
    pub fn column_count(&self) -> usize {
        self.rows.iter().map(|r| r.fields.len()).max().unwrap_or(0)
    }

    /// A row's fields; rows may differ in how many they have.
    pub fn row(&self, row: usize) -> Option<&[Field]> {
        self.rows.get(row).map(|r| r.fields.as_slice())
    }

    /// Where a row stands in the text, with its ending. It can be on several lines.
    pub fn stretch(&self, row: usize) -> Option<std::ops::Range<usize>> {
        self.rows.get(row).map(|row| row.start()..row.next)
    }

    /// Whether a row of the table is just this part of the text.
    pub fn is_row(&self, stretch: &std::ops::Range<usize>) -> bool {
        let found = self.rows.binary_search_by_key(&stretch.start, Row::start);
        found.is_ok_and(|at| self.rows[at].next == stretch.end)
    }

    pub fn value(&self, row: usize, column: usize) -> &str {
        let field = self.row(row).and_then(|r| r.get(column));
        field.map_or("", |f| f.value.as_str())
    }

    /// A value as the file writes it. It stays in quotes if it was in them.
    fn written(&self, value: &str, quoted: bool) -> String {
        let special = value.contains([self.delimiter, '"', '\r', '\n']);
        if special || quoted {
            in_quotes(value)
        } else {
            value.to_owned()
        }
    }

    fn set(
        &self,
        text: &str,
        at: (usize, usize),
        seen: &str,
        value: &str,
    ) -> Result<Vec<TextEdit>, Refusal> {
        let row = self.rows.get(at.0).ok_or(Refusal("no such row"))?;
        if at.1 >= CsvLimits::default().columns {
            return Err(BIG);
        }
        if self.value(at.0, at.1) != seen {
            return Err(Refusal("the field changed since it was read"));
        }
        if seen == value {
            return Ok(Vec::new());
        }
        let Some(field) = row.fields.get(at.1) else {
            let missing = at.1 + 1 - row.fields.len();
            let between = self.delimiter.to_string().repeat(missing);
            let written = between + &self.written(value, false);
            return Ok(vec![over(text, row.end(), row.end(), written)]);
        };
        // Alone on its line, nothing at all would be no row.
        let only = value.is_empty() && row.fields.len() == 1;
        let written = self.written(value, field.quoted || only);
        Ok(vec![over(text, field.start, field.end, written)])
    }

    fn insert_row(&self, text: &str, row: usize, values: &[String]) -> Result<TextEdit, Refusal> {
        if values.is_empty() || values.len() > CsvLimits::default().columns {
            return Err(Refusal("a row needs at least one field and not too many"));
        }
        let only = values.len() == 1 && values[0].is_empty();
        let written: Vec<String> = values.iter().map(|v| self.written(v, only)).collect();
        let line = written.join(&self.delimiter.to_string());
        if let Some(next) = self.rows.get(row) {
            return Ok(over(text, next.start(), next.start(), line + "\n"));
        }
        if row != self.rows.len() {
            return Err(Refusal("no such row"));
        }
        // A file whose last line isn't ended stays one.
        let open = self.rows.last().is_some_and(|last| last.end() == last.next);
        let line = if open {
            format!("\n{line}")
        } else {
            line + "\n"
        };
        Ok(over(text, text.len(), text.len(), line))
    }

    fn remove_row(&self, text: &str, row: usize) -> Result<TextEdit, Refusal> {
        let gone = self.rows.get(row).ok_or(Refusal("no such row"))?;
        let open = gone.end() == gone.next;
        let before = row.checked_sub(1).map(|row| &self.rows[row]);
        // An empty line is a row only as long as it is ended.
        let before = before.filter(|row| open && row.start() < row.end());
        let start = before.map_or(gone.start(), Row::end);
        Ok(over(text, start, gone.next, String::new()))
    }

    fn insert_column(&self, text: &str, column: usize) -> Result<Vec<TextEdit>, Refusal> {
        let widest = self.column_count();
        if column > widest || widest >= CsvLimits::default().columns {
            return Err(Refusal("no such column"));
        }
        let rows = self.rows.iter().filter(|r| column <= r.fields.len());
        let edits = rows.map(|row| {
            let at = row.fields.get(column).map_or(row.end(), |f| f.start);
            over(text, at, at, self.delimiter.to_string())
        });
        Ok(edits.collect())
    }

    fn remove_column(&self, text: &str, column: usize) -> Result<Vec<TextEdit>, Refusal> {
        if column >= self.column_count() {
            return Err(Refusal("no such column"));
        }
        if self.column_count() == 1 {
            return Err(Refusal("the only column can't be removed"));
        }
        let rows = self.rows.iter().filter(|r| column < r.fields.len());
        let edits = rows.map(|row| {
            let field = &row.fields[column];
            let (start, end) = match (row.fields.get(column + 1), column) {
                (Some(next), _) => (field.start, next.start),
                (None, 0) => (field.start, field.end),
                (None, _) => (row.fields[column - 1].end, field.end),
            };
            // A row that has nothing left keeps its place, empty. If its line is ended, that
            // shows it.
            let left = match row.fields.as_slice() {
                [_] => true,
                [first, second] => {
                    let left = if column == 0 { second } else { first };
                    left.start == left.end && row.end() == row.next
                }
                _ => false,
            };
            over(text, start, end, if left { "\"\"" } else { "" }.to_owned())
        });
        Ok(edits.collect())
    }

    /// Whether a text gives the same table to whoever isn't told this grid's delimiter. Every
    /// program that opens the file has to find out for itself.
    pub fn is_clear(&self, text: &str) -> bool {
        let limits = CsvLimits::default();
        let own = (self.byte(), self.start);
        let likely = told(text).unwrap_or_else(|| (delimiter(text, &limits), 0));
        let values = |from| -> Option<Vec<Vec<String>>> {
            let rows = read(text, from, usize::MAX, &limits).ok()?.into_iter();
            let values = |row: Row| row.fields.into_iter().map(|field| field.value).collect();
            Some(rows.map(values).collect())
        };
        likely == own || values(own).is_some_and(|own| Some(own) == values(likely))
    }

    fn byte(&self) -> u8 {
        u8::try_from(self.delimiter).unwrap_or(b',')
    }

    /// The same edits, which made `made` of `text`, and with them quotes round each field among
    /// the first rows by which somebody could take another character for the delimiter.
    fn cleared(&self, text: &str, edits: &[TextEdit], made: &str) -> Vec<TextEdit> {
        let limits = CsvLimits::default();
        let rows = read(made, (self.byte(), self.start), SAMPLE, &limits).unwrap_or_default();
        let odd = |value: &str| {
            value.contains(|c: char| {
                c == '"' || (c != self.delimiter && DELIMITERS.map(char::from).contains(&c))
            })
        };
        // A first row that reads as the line which names the delimiter would be none.
        let names = self.start == 0 && told(made).is_some();
        let fields = rows.iter().flat_map(|row| &row.fields).enumerate();
        let fields = fields
            .filter(|(at, field)| !field.quoted && (odd(&field.value) || (names && *at == 0)));
        // Stretches of `made`: with what comes in place of it, or just what an edit has made.
        let fields =
            fields.map(|(_, field)| (field.start, field.end, Some(in_quotes(&field.value))));
        let mut stretches: Vec<(usize, usize, Option<String>)> = fields.collect();
        let mut grown = 0_isize;
        for edit in edits {
            let start = edit.start.saturating_add_signed(grown);
            stretches.push((start, start + edit.text.len(), None));
            grown += grows(edit);
        }
        stretches.sort_by_key(|(start, end, _)| (*start, *end));
        let (mut found, mut grown, mut own) = (Vec::new(), 0_isize, edits.iter());
        let mut stretches = stretches.into_iter().peekable();
        while let Some(first) = stretches.next() {
            let (from, mut to) = (first.0, first.1);
            // Those that meet become one edit.
            let mut all = vec![first];
            while let Some(next) = stretches.next_if(|next| next.0 <= to) {
                to = to.max(next.1);
                all.push(next);
            }
            let start = from.saturating_add_signed(-grown);
            let (mut new, mut at) = (String::new(), from);
            for (start, end, with) in all {
                if let Some(with) = with {
                    new += &made[at..start];
                    new += &with;
                    at = end;
                } else {
                    grown += own.next().map_or(0, grows);
                }
            }
            new += &made[at..to];
            found.push(over(text, start, to.saturating_add_signed(-grown), new));
        }
        found
    }

    /// The edits to `text`, which this grid was read from, that `edit` takes.
    ///
    /// A file doesn't say which character parts its columns. If it was clear from this text, it
    /// still is afterwards, or the edit is refused.
    pub fn plan(&self, text: &str, edit: &CsvEdit) -> Result<Vec<TextEdit>, Refusal> {
        let edits = self.planned(text, edit)?;
        let Some(made) = after(text, &edits) else {
            return Ok(edits);
        };
        if !self.is_clear(text) || self.is_clear(&made) {
            return Ok(edits);
        }
        let edits = self.cleared(text, &edits, &made);
        let clear = after(text, &edits).is_some_and(|made| self.is_clear(&made));
        if clear { Ok(edits) } else { Err(UNCLEAR) }
    }

    fn planned(&self, text: &str, edit: &CsvEdit) -> Result<Vec<TextEdit>, Refusal> {
        if self.rows.last().map_or(self.start, |r| r.next) != text.len() {
            return Err(Refusal("the text changed since it was read"));
        }
        match edit {
            CsvEdit::Set {
                row,
                column,
                seen,
                value,
            } => self.set(text, (*row, *column), seen, value),
            CsvEdit::InsertRow { row, values } => Ok(vec![self.insert_row(text, *row, values)?]),
            CsvEdit::RemoveRow { row } => Ok(vec![self.remove_row(text, *row)?]),
            CsvEdit::InsertColumn { column } => self.insert_column(text, *column),
            CsvEdit::RemoveColumn { column } => self.remove_column(text, *column),
        }
    }
}

fn in_quotes(value: &str) -> String {
    format!("\"{}\"", value.replace('"', "\"\""))
}

/// How much longer the text is after an edit.
fn grows(edit: &TextEdit) -> isize {
    edit.text.len() as isize - (edit.end - edit.start) as isize
}

/// The text after edits that stand in their order. None if they don't fit it.
fn after(text: &str, edits: &[TextEdit]) -> Option<String> {
    let (mut made, mut at) = (String::with_capacity(text.len()), 0);
    for edit in edits {
        made += text.get(at..edit.start)?;
        made += &edit.text;
        at = edit.end;
    }
    made += text.get(at..)?;
    Some(made)
}

/// An edit of the text as it stands. A place the text doesn't have, as when it
/// isn't the one the grid was read from, is found out when the edit is made.
fn over(text: &str, start: usize, end: usize, new: String) -> TextEdit {
    TextEdit {
        start,
        end,
        seen: text.get(start..end).unwrap_or_default().to_owned(),
        text: new,
    }
}
