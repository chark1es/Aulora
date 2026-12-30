//! What a file holds, piece by piece, so that a phone only draws what is in view. How a line or
//! a cell of a document looks is in `aulora-client-edit`, which the desktop uses too.

use aulora_api::{
    documents::{self, Block, Content, Horizontal, TextKind, Word},
    notes::MAX_BODY,
};
use aulora_client_edit::{
    look::{self, Look, Table, TableCell, letters},
    region::Region,
};
use aulora_client_files::viewer::Viewer;
use aulora_drive::{Doc, Sheet};

use crate::{
    prose::{self, Kind, Line, Prose},
    text::{self, Mark},
    view::{Cell, Cells},
};

/// So many pieces are shown until someone asks for more.
const ROWS: usize = 400;
/// So many columns of a table are beside each other. With more, large text has no room.
pub(super) const COLUMNS: usize = 3;
/// So many columns of a table can be shown at all. A sheet can have 16,384.
const MOST_COLUMNS: usize = 200;
/// A line that has more bytes becomes several pieces.
const LONG: usize = 2_000;
/// Of a cell in a table, in characters. A row of its own has more of it.
const MOST_IN_CELL: usize = 120;
/// Of a cell by itself, in characters. Nothing on a phone draws a text without an end.
const MOST_ALONE: usize = 10_000;
const NOT_SHOWN: &str = "(not shown here)";
/// Stands in a text for a picture and the like.
const OBJECT: char = '\u{fffc}';

#[derive(Debug, PartialEq)]
pub(crate) enum Piece {
    Line(Line),
    /// Of this table, this row.
    Row(usize, usize),
}

/// One open file, as far as it is here. Anyone can have made it, so there are never more pieces
/// than one beyond those that are shown, however long the file is.
#[derive(Debug)]
pub(crate) struct Reading {
    /// The version, and how many parts of it these pieces are from.
    from: Option<(i64, usize)>,
    pub pieces: Vec<Piece>,
    pub tables: Vec<Table>,
    /// The tables are all there is, and one of them is shown at a time.
    pub is_book: bool,
    /// Which one.
    pub sheet: usize,
    /// The first column of it that is shown.
    pub column: usize,
    pub most: usize,
    /// Numbers are written as people do it there.
    region: Region,
}

impl Default for Reading {
    fn default() -> Self {
        Self {
            from: None,
            pieces: vec![],
            tables: vec![],
            is_book: false,
            sheet: 0,
            column: 0,
            most: ROWS,
            region: Region::default(),
        }
    }
}

impl Reading {
    /// Whether the phone is in another region than when this was read.
    fn has_moved(&mut self, region: Region) -> bool {
        std::mem::replace(&mut self.region, region) != region
    }

    /// Follows what is there of this version of the file now.
    pub fn follow(&mut self, sheet: Option<&Sheet>, revision: Option<i64>, region: Region) {
        let found = sheet.zip(revision);
        let found = found.and_then(|(sheet, own)| Some((sheet, own, sheet.content_of(own)?)));
        let Some((sheet, revision, content)) = found else {
            if self.from.is_some() || !self.pieces.is_empty() {
                // Nothing of it may stay.
                *self = Self::default();
            }
            return;
        };
        let (parts, all) = sheet.progress(revision);
        if self.has_moved(region) || is_due(self.from, (revision, parts), all) {
            self.from = Some((revision, parts));
            let viewer = sheet.shown().map(|shown| shown.viewer);
            self.read(content, viewer);
        }
    }

    /// The same for a Google document as a whole. The one before stays until a newer one is here.
    pub fn follow_doc(&mut self, doc: Option<&Doc>, region: Region) {
        let whole = doc.and_then(Doc::overview);
        let found = whole.and_then(|own| Some((own.modified_at()?, own.content()?)));
        let Some((at, content)) = found else {
            if self.from.is_some() {
                *self = Self::default();
            }
            return;
        };
        let from = Some((at, 1));
        if self.has_moved(region) || self.from != from {
            self.from = from;
            self.read(content, None);
        }
    }

    pub(super) fn read(&mut self, content: &Content, viewer: Option<Viewer>) {
        (self.pieces, self.tables) = (vec![], vec![]);
        self.is_book = false;
        match content {
            Content::Text(text) => {
                let text = text.text.concat();
                let most = self.most + 1;
                let lines = match viewer {
                    // Longer than any note, it is shown as it is written.
                    Some(Viewer::Text(TextKind::Markdown)) if text.len() <= MAX_BODY => {
                        prose::lines(&text)
                    }
                    Some(Viewer::Text(TextKind::Code)) => code(&text, most),
                    _ => plain(&text, most),
                };
                self.add(lines);
            }
            Content::Word(word) => self.read_word(word),
            Content::Deck(_) => {
                let lines = look::lines(content);
                self.add(lines.iter().filter_map(|line| drawn(line, true)));
            }
            Content::Workbook(_) | Content::Grid(_) => {
                self.is_book = true;
                self.tables = look::tables(content, self.region);
                self.show_sheet(self.sheet);
            }
            // The app draws these from their bytes, or from pictures of the server.
            Content::Pdf(_) | Content::Picture(_) => {}
        }
    }

    /// There is more than anyone sees, so nothing else has to be read now.
    fn is_full(&self) -> bool {
        self.pieces.len() > self.most
    }

    fn add(&mut self, lines: impl IntoIterator<Item = Line>) {
        for line in lines {
            if self.is_full() {
                return;
            }
            self.pieces.extend(split(line).into_iter().map(Piece::Line));
        }
    }

    /// Shows this table of a workbook.
    pub fn show_sheet(&mut self, sheet: usize) {
        if sheet != self.sheet {
            (self.column, self.most) = (0, ROWS);
        }
        self.sheet = sheet.min(self.tables.len().saturating_sub(1));
        if !self.is_book {
            return;
        }
        let table = self.tables.get(self.sheet);
        if table.is_none_or(|table| self.column >= table.columns) {
            self.column = 0;
        }
        // The number beside each row tells where some are left out.
        let filled = table.map(|table| table.filled(self.most + 1));
        let filled = filled.into_iter().flatten();
        self.pieces = filled.map(|row| Piece::Row(self.sheet, row)).collect();
    }

    pub fn show_columns(&mut self, from: usize) {
        self.column = from;
    }

    /// The next `follow` reads them.
    pub fn show_more(&mut self) {
        self.most += ROWS;
        self.from = None;
    }

    fn read_word(&mut self, word: &Word) {
        // Once for the whole document: it can have thousands of styles, and of tables too.
        let mut one = Content::Word(Word {
            styles: word.styles.clone(),
            blocks: vec![],
        });
        for block in &word.blocks {
            if self.is_full() {
                return;
            }
            if let Block::Table(table) = block {
                self.read_table(table);
                continue;
            }
            if let Content::Word(own) = &mut one {
                own.blocks = vec![block.clone()];
            }
            let lines = look::lines(&one);
            self.add(lines.iter().filter_map(|line| drawn(line, false)));
        }
    }

    fn read_table(&mut self, table: &documents::Table) {
        let mut own = Table::new(String::new(), self.region);
        for (row, cells) in table.rows.iter().enumerate() {
            if self.is_full() {
                break;
            }
            let mut column = 0;
            for cell in &cells.cells {
                // The file says how wide a cell is, so it can be anything.
                if column >= MOST_COLUMNS {
                    break;
                }
                let blocks = if cell.continues {
                    vec![]
                } else {
                    cell.blocks.clone()
                };
                let styles = vec![];
                let lines = look::lines(&Content::Word(Word { styles, blocks }));
                let words: Vec<String> = lines.iter().map(|line| shown(&line.text)).collect();
                let filled = TableCell {
                    shown: words.join("\n"),
                    ..TableCell::default()
                };
                own.put(row, column, filled);
                column += usize::try_from(cell.span).unwrap_or(MOST_COLUMNS).max(1);
            }
            self.pieces.push(Piece::Row(self.tables.len(), row));
        }
        self.tables.push(own);
    }

    /// The first column that is shown of this table. Only a workbook goes on to others.
    fn first(&self) -> usize {
        if self.is_book { self.column } else { 0 }
    }

    /// The letters above the columns that are shown.
    pub fn head(&self) -> Option<Cells> {
        let table = self.tables.get(self.sheet).filter(|_| self.is_book)?;
        let all = shown_columns(table, self.first()).map(|column| Cell {
            label: String::new(),
            words: letters(column),
            is_strong: true,
            is_end: false,
            is_cut: false,
        });
        let all: Vec<Cell> = all.collect();
        (!all.is_empty()).then(|| Cells {
            number: Some(String::new()),
            all,
        })
    }

    /// A row of a table, as far as it fits beside each other.
    pub fn cells(&self, table: usize, row: usize) -> Option<Cells> {
        let own = self.tables.get(table)?;
        let all = shown_columns(own, self.first()).map(|column| {
            let cell = own.get(row, column);
            let cell = cell.as_deref();
            let words = cell.map_or("", |cell| cell.shown.as_str());
            // As every program for tables does it. Only a workbook says which side it is.
            let is_end = match cell.and_then(|cell| cell.side) {
                Some(side) => side == Horizontal::Right,
                None => words.parse::<f64>().is_ok(),
            };
            Cell {
                label: self.column_name(table, column),
                words: clip(words),
                is_cut: words.chars().nth(MOST_IN_CELL).is_some(),
                is_strong: cell.is_some_and(|cell| cell.marks.bold),
                is_end: self.is_book && is_end,
            }
        });
        Some(Cells {
            number: self.number(row),
            all: all.collect(),
        })
    }

    /// What stands beside a row. A table in a document has no numbers.
    fn number(&self, row: usize) -> Option<String> {
        self.is_book.then(|| (row + 1).to_string())
    }

    pub fn row_name(&self, row: usize) -> String {
        format!("Row {}", row + 1)
    }

    pub fn column_name(&self, table: usize, column: usize) -> String {
        if self.is_book {
            return format!("Column {}", letters(column));
        }
        let head = self.tables.get(table).and_then(|own| own.get(0, column));
        let head = head.map(|cell| clip(&cell.shown)).unwrap_or_default();
        if head.is_empty() {
            format!("Column {}", column + 1)
        } else {
            head
        }
    }

    /// The columns that can be shown together, from the first one.
    pub fn groups(&self) -> Vec<(usize, String)> {
        let table = self.tables.get(self.sheet).filter(|_| self.is_book);
        let columns = table.map_or(0, columns);
        let from = (0..columns).step_by(COLUMNS);
        let name = |from: usize| {
            let to = (from + COLUMNS).min(columns) - 1;
            if from == to {
                letters(from)
            } else {
                format!("{} to {}", letters(from), letters(to))
            }
        };
        from.map(|from| (from, name(from))).collect()
    }
}

/// How many of its columns can be shown.
pub(super) fn columns(table: &Table) -> usize {
    table.columns.min(MOST_COLUMNS)
}

/// Whether a table has more of them.
pub(super) fn is_cut(table: &Table) -> bool {
    table.columns > MOST_COLUMNS
}

fn shown_columns(table: &Table, from: usize) -> std::ops::Range<usize> {
    from..(from + COLUMNS).min(columns(table)).max(from)
}

fn shown(text: &str) -> String {
    text.replace(OBJECT, NOT_SHOWN)
}

/// The first `most` characters. The second is false if that is all of it.
fn shorten(words: &str, most: usize) -> (String, bool) {
    let end = words.char_indices().nth(most).map(|(end, _)| end);
    match end {
        Some(end) => (format!("{}…", &words[..end]), true),
        None => (words.to_owned(), false),
    }
}

/// A name, or a cell among others.
pub(super) fn clip(words: &str) -> String {
    shorten(words, MOST_IN_CELL).0
}

/// A cell by itself, and whether something of it is missing.
pub(super) fn alone(words: &str) -> (String, bool) {
    shorten(words, MOST_ALONE)
}

/// Whether what is there now has to be read. Each time goes through all of it, so a long file isn't
/// read again with every part, but each time that there is twice as much, and at its end.
fn is_due(had: Option<(i64, usize)>, (revision, parts): (i64, usize), all: Option<usize>) -> bool {
    let Some((_, before)) = had.filter(|(own, _)| *own == revision) else {
        return true;
    };
    parts < before || (parts > before && (all == Some(parts) || parts >= before * 2))
}

/// A line of a document or of a slide. Nothing for one that is empty.
fn drawn(line: &look::Line, is_slide: bool) -> Option<Line> {
    let mut words = shown(&line.text);
    let (kind, depth) = match line.look {
        // The title of a slide stands below its number.
        Look::Heading(_) if is_slide => (Kind::Heading(3), 0),
        Look::Heading(level) => (Kind::Heading(level.clamp(1, 6)), 0),
        Look::Slide(_) => (Kind::Heading(2), 0),
        Look::Item(level) => (Kind::Item("•".into()), level),
        Look::Missing if is_slide => {
            words = format!("{words} {NOT_SHOWN}");
            (Kind::Paragraph, 0)
        }
        Look::Plain | Look::Cell | Look::Missing => (Kind::Paragraph, 0),
    };
    if words.trim().is_empty() {
        return None;
    }
    Some(Line {
        prose: Prose {
            kind,
            goes_on: false,
            marks: marked(line),
        },
        words,
        depth,
        tick: None,
    })
}

/// Which parts of a line are bold or italic, counted in what is shown of it. They are in the order
/// in which they begin.
fn marked(line: &look::Line) -> Vec<Mark> {
    let (mut bold, mut italic) = (Vec::<Mark>::new(), Vec::<Mark>::new());
    let (mut at, mut from) = (0, 0);
    let mut add = |end: usize, is_bold: bool, is_italic: bool| {
        let to = from + shown(&line.text[at..end]).encode_utf16().count();
        for (is_so, all, look) in [
            (is_bold, &mut bold, text::Look::Bold),
            (is_italic, &mut italic, text::Look::Italic),
        ] {
            match all.last_mut() {
                _ if !is_so || from == to => {}
                Some(last) if last.to == from => last.to = to,
                _ => all.push(Mark { from, to, look }),
            }
        }
        (at, from) = (end, to);
    };
    let usual = line.marks;
    for part in &line.parts {
        let own = &part.format;
        add(part.range.start, usual.bold, usual.italic);
        add(
            part.range.end,
            own.bold.unwrap_or(usual.bold),
            own.italic.unwrap_or(usual.italic),
        );
    }
    add(line.text.len(), usual.bold, usual.italic);
    bold.append(&mut italic);
    bold.sort_by_key(|mark| mark.from);
    bold
}

/// A long line in several parts, each of which ends with a word if it can.
fn parts(line: &str) -> Vec<&str> {
    let mut all = vec![];
    let mut rest = line;
    while rest.len() > LONG {
        let mut end = LONG;
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        let end = rest[..end].rfind(' ').map_or(end, |space| space + 1);
        let (part, after) = rest.split_at(end);
        all.push(part);
        rest = after;
    }
    all.push(rest);
    all
}

/// The same for a line that has marks already. Each part has those that touch it.
fn split(line: Line) -> Vec<Line> {
    if line.words.len() <= LONG {
        return vec![line];
    }
    let (mut all, mut from) = (vec![], 0);
    // They come in the order in which they begin. Each part looks only at those that aren't over,
    // since a file can have very many.
    let mut later = line.prose.marks.into_iter().peekable();
    let mut open: Vec<Mark> = vec![];
    for part in parts(&line.words) {
        let to = from + part.encode_utf16().count();
        open.retain(|mark| mark.to > from);
        while let Some(mark) = later.next_if(|mark| mark.from < to) {
            open.push(mark);
        }
        let marks = open.iter().filter(|mark| mark.to > from);
        let marks = marks.map(|mark| Mark {
            from: mark.from.max(from) - from,
            to: mark.to.min(to) - from,
            look: mark.look.clone(),
        });
        let kind = match &line.prose.kind {
            // It has one dot, before its beginning.
            Kind::Item(_) if from > 0 => Kind::Paragraph,
            own => own.clone(),
        };
        all.push(Line {
            words: part.to_owned(),
            prose: Prose {
                kind,
                goes_on: line.prose.goes_on || from > 0,
                marks: marks.collect(),
            },
            depth: line.depth,
            // Only the first part has the box.
            tick: line.tick.filter(|_| from == 0),
        });
        from = to;
    }
    all
}

fn pieces(line: &str, kind: &Kind, goes_on: bool, all: &mut Vec<Line>) {
    for (at, part) in parts(line).into_iter().enumerate() {
        all.push(Line {
            words: part.to_owned(),
            prose: Prose {
                goes_on: goes_on || at > 0,
                ..Prose::plain(kind.clone())
            },
            depth: 0,
            tick: None,
        });
    }
}

/// An empty line is only room between others, so that nobody has to hear of it.
fn plain(text: &str, most: usize) -> Vec<Line> {
    let (mut all, mut goes_on) = (vec![], false);
    for line in text.lines() {
        if all.len() >= most {
            break;
        }
        if line.trim().is_empty() {
            goes_on = false;
            continue;
        }
        pieces(line, &Kind::Paragraph, goes_on, &mut all);
        goes_on = true;
    }
    all
}

/// Every line stays, because it can mean something.
fn code(text: &str, most: usize) -> Vec<Line> {
    let mut all = vec![];
    for (at, line) in text.lines().take(most).enumerate() {
        pieces(line, &Kind::Code, at > 0, &mut all);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::documents::{
        CellContent, Deck, Grid, Sheet as Leaf, Table as WordTable, Text, Workbook,
    };
    use serde_json::json;

    fn read(content: &Content, viewer: Viewer) -> Reading {
        let mut reading = Reading::default();
        reading.read(content, Some(viewer));
        reading
    }

    fn text(words: &str) -> Content {
        // It comes in parts that can end anywhere.
        let (first, second) = words.split_at(words.len() / 2);
        Content::Text(Text {
            kind: TextKind::Text,
            text: vec![first.into(), second.into()],
        })
    }

    fn lines(reading: &Reading) -> Vec<(&str, bool)> {
        let is_line = |piece: &Piece| matches!(piece, Piece::Line(_));
        assert!(reading.pieces.iter().all(is_line));
        let all = reading.pieces.iter().filter_map(|piece| match piece {
            Piece::Line(line) => Some((line.words.as_str(), line.prose.goes_on)),
            Piece::Row(..) => None,
        });
        all.collect()
    }

    #[test]
    fn a_text_keeps_its_lines_and_a_code_its_empty_ones() {
        let content = text("one\ntwo\n\nthree\n");
        let plain = read(&content, Viewer::Text(TextKind::Text));
        assert_eq!(
            lines(&plain),
            [("one", false), ("two", true), ("three", false)]
        );
        let code = read(&content, Viewer::Text(TextKind::Code));
        assert_eq!(
            lines(&code),
            [("one", false), ("two", true), ("", true), ("three", true)]
        );
    }

    #[test]
    fn a_file_with_many_lines_makes_no_more_pieces_than_are_shown() {
        for (kind, line) in [
            (TextKind::Text, "a\n"),
            (TextKind::Code, "a\n"),
            (TextKind::Markdown, "# a\n"),
        ] {
            let many = text(&line.repeat(5_000));
            let mut reading = read(&many, Viewer::Text(kind));
            // One more tells that there is more.
            assert_eq!(reading.pieces.len(), ROWS + 1);
            reading.show_more();
            reading.read(&many, Some(Viewer::Text(kind)));
            assert_eq!(reading.pieces.len(), 2 * ROWS + 1);
        }
        let rows = vec![vec!["a".to_owned()]; 5_000];
        let grid = read(&Content::Grid(Grid { rows }), Viewer::Grid);
        assert_eq!(grid.pieces.len(), ROWS + 1);
    }

    #[test]
    fn a_sheet_with_one_cell_far_away_is_one_row_and_few_columns() {
        let mut table = Table::new("Plan".to_owned(), Region::default());
        let far = TableCell {
            shown: "far".to_owned(),
            ..TableCell::default()
        };
        table.put(1_048_575, 16_383, far);
        assert_eq!(table.filled(ROWS), [1_048_575]);
        assert!(is_cut(&table) && columns(&table) == MOST_COLUMNS);
    }

    #[test]
    fn a_long_file_is_read_a_few_times_and_not_with_every_part() {
        let (mut had, mut times) = (None, 0);
        for parts in 1..=64 {
            if is_due(had, (7, parts), Some(64)) {
                had = Some((7, parts));
                times += 1;
            }
        }
        // All of it counts in the end.
        assert_eq!((had, times), (Some((7, 64)), 7));
        assert!(!is_due(had, (7, 64), Some(64)));
        assert!(is_due(had, (8, 1), Some(64)), "another version");
        assert!(is_due(had, (7, 1), Some(64)), "it is read again");
    }

    #[test]
    fn a_long_paragraph_keeps_its_looks_in_every_part() {
        let words = "größer ".repeat(1_000);
        let to = words.encode_utf16().count();
        let mark = |from, to, look| Mark { from, to, look };
        let line = Line {
            prose: Prose {
                kind: Kind::Item("•".into()),
                goes_on: false,
                marks: vec![
                    mark(0, to, text::Look::Bold),
                    mark(7, 13, text::Look::Italic),
                ],
            },
            words: words.clone(),
            depth: 2,
            tick: None,
        };
        let all = split(line);
        let whole: String = all.iter().map(|line| line.words.as_str()).collect();
        assert_eq!(whole, words);
        for (at, line) in all.iter().enumerate() {
            let units = line.words.encode_utf16().count();
            assert!(line.words.len() <= LONG && line.depth == 2);
            assert_eq!(line.prose.marks[0], mark(0, units, text::Look::Bold));
            // Only the first one has the word that is in italics, and the dot.
            assert_eq!(line.prose.marks.len(), if at == 0 { 2 } else { 1 });
            assert_eq!(line.prose.goes_on, at > 0);
            assert_eq!(matches!(line.prose.kind, Kind::Item(_)), at == 0);
        }
        assert_eq!(all[0].prose.marks[1], mark(7, 13, text::Look::Italic));
    }

    #[test]
    fn a_cell_without_an_end_is_cut_also_by_itself() {
        let (words, is_cut) = alone(&"ü".repeat(MOST_ALONE + 1));
        assert!(is_cut && words.chars().count() == MOST_ALONE + 1);
        assert_eq!(alone("40"), ("40".to_owned(), false));
    }

    #[test]
    fn a_very_long_line_is_several_pieces_and_loses_nothing() {
        let long = "größer ".repeat(1_000);
        let reading = read(&text(&long), Viewer::Text(TextKind::Text));
        let lines = lines(&reading);
        assert!(lines.len() > 3 && lines.iter().all(|(line, _)| line.len() <= LONG));
        assert!(
            lines[..lines.len() - 1]
                .iter()
                .all(|(l, _)| l.ends_with(' '))
        );
        let all: String = lines.iter().map(|(line, _)| *line).collect();
        assert_eq!(all, long);
        // Without any place between words too.
        let solid = "ü".repeat(3_000);
        let whole: String = parts(&solid).concat();
        assert_eq!(whole, solid);
    }

    #[test]
    fn a_table_shows_a_few_columns_and_names_the_others() {
        let row = |cells: &[&str]| cells.iter().map(|cell| (*cell).to_owned()).collect();
        let mut wide: Vec<String> = row(&["Hut", "Beds", "Open", "Price"]);
        wide.push("n".repeat(500));
        let rows = vec![wide, vec![], row(&["Mera", "12", "", "40"])];
        let mut reading = read(&Content::Grid(Grid { rows }), Viewer::Grid);
        // The empty row is left out, and the number says so.
        assert_eq!(reading.pieces, [Piece::Row(0, 0), Piece::Row(0, 2)]);
        let cells = reading.cells(0, 2).unwrap();
        assert_eq!(cells.number.as_deref(), Some("3"));
        let words: Vec<&str> = cells.all.iter().map(|cell| cell.words.as_str()).collect();
        assert_eq!(words, ["Mera", "12", ""]);
        assert!(cells.all[1].is_end && !cells.all[0].is_end);
        assert_eq!(cells.spoken(), "Row 3, Column A: Mera, Column B: 12");
        let groups = [(0, "A to C".to_owned()), (3, "D to E".to_owned())];
        assert_eq!(reading.groups(), groups);
        reading.show_columns(3);
        assert_eq!(reading.head().unwrap().all[0].words, "D");
        let cells = reading.cells(0, 0).unwrap();
        assert_eq!(cells.all[0].words, "Price");
        assert_eq!(cells.all[1].words.chars().count(), MOST_IN_CELL + 1);
    }

    #[test]
    fn a_workbook_shows_one_sheet_at_a_time() {
        let leaf = |name: &str, hidden: bool| Leaf {
            name: name.into(),
            hidden,
            cells: true,
            columns: vec![],
            rows: vec![],
            merged: vec![],
            frozen: (0, 0),
        };
        let cell = |at: &str, value: f64| documents::Cell {
            at: at.into(),
            holds: CellContent::Number(value),
            result: None,
            format: 0,
        };
        let sheets = vec![leaf("Plan", false), leaf("Old", true), leaf("Cost", false)];
        let cells = |sheet, at: &str| documents::Cells {
            sheet,
            cells: vec![cell(at, 7.)],
            parted: vec![],
        };
        let percent = documents::CellFormat {
            number: Some("0%".into()),
            ..documents::CellFormat::default()
        };
        let book = Workbook {
            sheets,
            formats: vec![percent],
            cells: vec![cells(0, "A1"), cells(1, "A1"), cells(2, "B5")],
            lines: vec![],
            from_1904: false,
        };
        let mut reading = read(&Content::Workbook(book), Viewer::Workbook);
        let names: Vec<&str> = reading.tables.iter().map(|own| own.name.as_str()).collect();
        assert_eq!(names, ["Plan", "Cost"]);
        assert_eq!(reading.pieces, [Piece::Row(0, 0)]);
        // A number stays at the right side, also with a sign behind it.
        let shown = &reading.cells(0, 0).unwrap().all[0];
        assert_eq!((shown.words.as_str(), shown.is_end), ("700%", true));
        reading.show_sheet(1);
        assert_eq!(reading.pieces, [Piece::Row(1, 4)]);
        // There can be fewer in the next version.
        reading.show_sheet(9);
        assert_eq!(reading.sheet, 1);
    }

    #[test]
    fn a_table_in_a_document_stands_where_it_belongs() {
        let paragraph = |index: usize, text: &str| {
            let own = json!({"block": "paragraph", "index": index, "text": text, "locked": [],
                "runs": [], "style": null, "align": null, "list": null});
            serde_json::from_value::<Block>(own).unwrap()
        };
        let cell = |span: u32, block: Block| documents::TableCell {
            span,
            continues: false,
            blocks: vec![block],
        };
        let row = |cells: Vec<documents::TableCell>| documents::TableRow { cells };
        let rows = vec![
            row(vec![
                cell(1, paragraph(1, "Hut")),
                cell(1, paragraph(2, "Beds")),
            ]),
            // Whoever made it can claim anything.
            row(vec![
                cell(u32::MAX, paragraph(3, "Mera")),
                cell(1, paragraph(4, "far")),
            ]),
        ];
        let table = Block::Table(WordTable { index: 0, rows });
        let word = Word {
            styles: vec![],
            blocks: vec![
                paragraph(0, "Before \u{fffc}"),
                table,
                paragraph(5, " "),
                paragraph(6, "After"),
            ],
        };
        let reading = read(&Content::Word(word), Viewer::Word);
        let words: Vec<String> = reading
            .pieces
            .iter()
            .map(|piece| match piece {
                Piece::Line(line) => line.words.clone(),
                Piece::Row(table, row) => reading.cells(*table, *row).unwrap().spoken(),
            })
            .collect();
        let wanted = ["Before (not shown here)", "Hut, Beds", "Hut: Mera", "After"];
        assert_eq!(words, wanted);
        assert!(reading.tables[0].columns <= MOST_COLUMNS);
    }

    #[test]
    fn a_part_of_a_paragraph_looks_as_the_file_says() {
        let own = json!({"block": "paragraph", "index": 0, "text": "\u{fffc} The 🌊 boat house",
        "locked": [], "style": null, "align": null, "list": null, "runs": [
            {"start": 0, "end": 8, "format": {}},
            {"start": 8, "end": 12, "format": {"bold": true}},
            {"start": 12, "end": 13, "format": {"bold": true, "italic": true}},
            {"start": 13, "end": 18, "format": {"italic": true}},
        ]});
        let word = Word {
            styles: vec![],
            blocks: vec![serde_json::from_value(own).unwrap()],
        };
        let reading = read(&Content::Word(word), Viewer::Word);
        let [Piece::Line(line)] = reading.pieces.as_slice() else {
            panic!("{:?}", reading.pieces);
        };
        assert_eq!(line.words, "(not shown here) The 🌊 boat house");
        let mark = |from, to, look| Mark { from, to, look };
        let wanted = [
            mark(24, 29, text::Look::Bold),
            mark(28, 34, text::Look::Italic),
        ];
        assert_eq!(line.prose.marks, wanted);
    }

    #[test]
    fn slides_are_read_one_after_the_other() {
        let shape = |name: &str, text: Option<usize>, placeholder: Option<&str>, words: &[&str]| {
            let paragraphs = words.iter().map(|words| {
                json!({"text": words, "locked": [], "runs": [], "align": null, "level": 0,
                    "list": null})
            });
            json!({"id": 1, "name": name, "kind": "shape", "placeholder": placeholder,
                "geometry": null, "inherited": false, "grouped": false, "fill": null,
                "line": {}, "text": text, "paragraphs": paragraphs.collect::<Vec<_>>()})
        };
        let deck = json!({"width": 1, "height": 1, "layouts": [], "slides": [{
            "hidden": false, "layout": null, "notes": false, "shapes": [
                shape("Title 1", Some(0), Some("title"), &["The huts"]),
                shape("Picture 2", None, None, &[]),
                shape("Text 3", Some(1), None, &["Closed in May", ""]),
            ],
        }]});
        let deck: Deck = serde_json::from_value(deck).unwrap();
        let reading = read(&Content::Deck(deck), Viewer::Deck);
        let words: Vec<&str> = lines(&reading).iter().map(|(words, _)| *words).collect();
        let wanted = [
            "Slide 1",
            "The huts",
            "Picture 2 (not shown here)",
            "Closed in May",
        ];
        assert_eq!(words, wanted);
    }
}
