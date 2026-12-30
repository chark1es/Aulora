//! Changes in the wire's words as requests of the Docs API.
//!
//! Google makes the requests of one call one after another, each with places as the one
//! before it left them. So every step is also made to the tree here, and the next one takes
//! its places from there. What Google would do in a way that can't be told beforehand is
//! refused.
use super::super::edit::Refusal;
use super::doc::{BREAK, Cell, Grid, NORMAL, Node, Par, Tab, Unit, linked};
use aulora_api::documents::{Align, ListItem, ListKind, TextFormat, WordEdit, is_address};
use serde_json::{Map, Value, json};
use std::ops::Range;

/// As in the server's own editors.
pub(super) const STEPS: usize = 100;
/// A table with more cells than this is no table that somebody wants to fill in.
const CELLS: usize = 2000;
const COLUMNS: usize = 20;
const LEVELS: u8 = 8;

const PLACE: &str = "that place isn't in the document";
const SEEN: &str = "the text there is another one";
const LAST: &str = "a cell or a document has to keep one paragraph";
const BEFORE_TABLE: &str = "Google keeps the paragraph in front of a table";
const HOLDS: &str = "a picture beside the text would go with it. Remove that in Google";
const UNEVEN: &str = "rows and columns of a table with merged cells can only be changed in Google";

fn no<T>(why: &'static str) -> Result<T, Refusal> {
    Err(Refusal::No(why.into()))
}

/// Where a paragraph or table is: its place among its siblings, after the row, cell and
/// place of each table around it.
struct Spot {
    path: Vec<usize>,
    /// Google's place of its first character.
    start: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum What {
    Paragraph,
    Table,
}

fn seek(
    body: &[Node],
    what: What,
    mut at: u32,
    left: &mut usize,
    path: &mut Vec<usize>,
) -> Option<u32> {
    for (index, node) in body.iter().enumerate() {
        let wanted = matches!(
            (node, what),
            (Node::Paragraph(_), What::Paragraph) | (Node::Table(_), What::Table)
        );
        if wanted {
            if *left == 0 {
                path.push(index);
                return Some(at);
            }
            *left -= 1;
        }
        if let Node::Table(grid) = node {
            let mut inner = at + 1;
            for (row, cells) in grid.rows.iter().enumerate() {
                inner += 1;
                for (column, cell) in cells.iter().enumerate() {
                    inner += 1;
                    path.extend([index, row, column]);
                    if let Some(found) = seek(&cell.body, what, inner, left, path) {
                        return Some(found);
                    }
                    path.truncate(path.len() - 3);
                    inner += super::doc::sizes(&cell.body);
                }
            }
        }
        at += node.size();
    }
    None
}

fn spot(body: &[Node], what: What, index: usize) -> Result<Spot, Refusal> {
    let (mut left, mut path) = (index, Vec::new());
    match seek(body, what, 0, &mut left, &mut path) {
        Some(start) => Ok(Spot { path, start }),
        None => no(PLACE),
    }
}

/// The siblings of a spot, and its place among them.
fn siblings<'a>(
    mut body: &'a mut Vec<Node>,
    path: &[usize],
) -> Result<(&'a mut Vec<Node>, usize), Refusal> {
    let mut rest = path;
    while let [index, row, column, after @ ..] = rest {
        let Some(Node::Table(grid)) = body.get_mut(*index) else {
            return no(PLACE);
        };
        let cell = grid.rows.get_mut(*row).and_then(|row| row.get_mut(*column));
        match cell {
            Some(cell) => body = &mut cell.body,
            None => return no(PLACE),
        }
        rest = after;
    }
    match rest {
        [index] if *index < body.len() => Ok((body, *index)),
        _ => no(PLACE),
    }
}

/// Makes requests for one tab, and the same changes to the tree.
pub(super) struct Plan<'a> {
    tab: &'a mut Tab,
    pub requests: Vec<Value>,
}

/// Google takes these out of a text without a word.
pub(super) fn typable(text: &str) -> bool {
    !text.chars().any(
        |c| matches!(c, '\0'..='\u{8}' | '\u{b}'..='\u{1f}' | '\u{e000}'..='\u{f8ff}' | '\u{fffc}'),
    )
}

pub(super) fn style_json(format: &TextFormat) -> Result<(Value, Vec<&'static str>), Refusal> {
    let (mut style, mut fields) = (Map::new(), Vec::new());
    let mut set = |name: &'static str, value: Value| {
        style.insert(name.into(), value);
        fields.push(name);
    };
    for (name, value) in [
        ("bold", format.bold),
        ("italic", format.italic),
        ("underline", format.underline),
        ("strikethrough", format.strike),
    ] {
        if let Some(value) = value {
            set(name, value.into());
        }
    }
    if let Some(size) = format.size {
        if !(2..=800).contains(&size) {
            return no("letters are from 1 to 400 points high");
        }
        let size = json!({"magnitude": f64::from(size) / 2.0, "unit": "PT"});
        set("fontSize", size);
    }
    if let Some(color) = &format.color {
        let number = u32::from_str_radix(color, 16);
        let (6, Ok(number)) = (color.len(), number) else {
            return no("a colour has six hexadecimal digits");
        };
        let part = |shift: u32| f64::from((number >> shift) & 0xff) / 255.0;
        let color = json!({"red": part(16), "green": part(8), "blue": part(0)});
        set("foregroundColor", json!({"color": {"rgbColor": color}}));
    }
    if let Some(font) = &format.font {
        if font.is_empty() || font.len() > 100 || font.chars().any(char::is_control) {
            return no("that isn't the name of a font");
        }
        set("weightedFontFamily", json!({"fontFamily": font}));
    }
    Ok((Value::Object(style), fields))
}

/// The look of a text once `format` is set.
pub(super) fn with(mut look: TextFormat, format: &TextFormat, clear: bool) -> TextFormat {
    if clear {
        look = TextFormat::default();
    }
    let TextFormat {
        bold,
        italic,
        underline,
        strike,
        size,
        color,
        font,
    } = format.clone();
    TextFormat {
        bold: bold.or(look.bold),
        italic: italic.or(look.italic),
        underline: underline.or(look.underline),
        strike: strike.or(look.strike),
        size: size.or(look.size),
        color: color.or(look.color),
        font: font.or(look.font),
    }
}

impl<'a> Plan<'a> {
    pub fn new(tab: &'a mut Tab) -> Result<Self, Refusal> {
        if !tab.exact {
            return no("this tab holds something that can only be edited in Google");
        }
        Ok(Self {
            tab,
            requests: Vec::new(),
        })
    }

    fn range(&self, start: u32, end: u32) -> Value {
        json!({"startIndex": start, "endIndex": end, "tabId": self.tab.id})
    }

    fn location(&self, index: u32) -> Value {
        json!({"index": index, "tabId": self.tab.id})
    }

    fn ask(&mut self, name: &str, request: Value) {
        self.requests.push(json!({ name: request }));
    }

    fn delete(&mut self, start: u32, end: u32) {
        let range = self.range(start, end);
        self.ask("deleteContentRange", json!({"range": range}));
    }

    fn insert(&mut self, index: u32, text: &str) {
        let location = self.location(index);
        self.ask("insertText", json!({"location": location, "text": text}));
    }

    /// The paragraph that the client saw, as something to change.
    fn paragraph(&mut self, index: usize, seen: &str) -> Result<(Spot, &mut Par), Refusal> {
        let spot = spot(&self.tab.body, What::Paragraph, index)?;
        let (nodes, at) = siblings(&mut self.tab.body, &spot.path)?;
        let Some(Node::Paragraph(par)) = nodes.get_mut(at) else {
            return no(PLACE);
        };
        if par.text() != seen {
            return no(SEEN);
        }
        if let Some(why) = par.closed {
            return no(why);
        }
        Ok((spot, par))
    }

    fn look(&mut self, format: TextFormat) -> u32 {
        let known = self.tab.looks.iter().position(|look| *look == format);
        let at = known.unwrap_or_else(|| {
            self.tab.looks.push(format);
            self.tab.looks.len() - 1
        });
        u32::try_from(at).unwrap_or(0)
    }

    pub fn step(&mut self, edit: &WordEdit) -> Result<(), Refusal> {
        match edit {
            WordEdit::Type {
                paragraph,
                seen,
                start,
                end,
                new,
            } => self.typed(*paragraph, seen, *start, *end, new),
            WordEdit::FormatText {
                paragraph,
                seen,
                start,
                end,
                format,
                clear,
            } => self.format_text(*paragraph, seen, (*start, *end), format, *clear),
            WordEdit::Link {
                paragraph,
                seen,
                start,
                end,
                target,
            } => self.link(*paragraph, seen, (*start, *end), target),
            WordEdit::FormatParagraph {
                paragraph,
                seen,
                style,
                align,
                list,
                no_list,
            } => self.format_paragraph(
                *paragraph,
                seen,
                style.as_deref(),
                *align,
                (*list, *no_list),
            ),
            WordEdit::SplitParagraph {
                paragraph,
                seen,
                at,
            } => self.split(*paragraph, seen, *at),
            WordEdit::JoinParagraphs { paragraph, seen } => self.join(*paragraph, seen),
            WordEdit::RemoveParagraph { paragraph, seen } => self.remove(*paragraph, seen),
            WordEdit::InsertTable {
                paragraph,
                seen,
                rows,
                columns,
            } => self.insert_table(*paragraph, seen, *rows, *columns),
            WordEdit::InsertRow { table, seen, row } => self.row(*table, *seen, *row, true),
            WordEdit::RemoveRow { table, seen, row } => self.row(*table, *seen, *row, false),
            WordEdit::InsertColumn {
                table,
                seen,
                column,
            } => self.column(*table, *seen, *column, true),
            WordEdit::RemoveColumn {
                table,
                seen,
                column,
            } => self.column(*table, *seen, *column, false),
        }
    }

    fn typed(
        &mut self,
        paragraph: usize,
        seen: &str,
        start: usize,
        end: usize,
        new: &str,
    ) -> Result<(), Refusal> {
        if !typable(new) {
            return no("the text has characters that Google Docs doesn't keep");
        }
        let (spot, par) = self.paragraph(paragraph, seen)?;
        let Some(old) = par.units.get(start..end) else {
            return no(PLACE);
        };
        if let Some(why) = old.iter().find_map(|unit| unit.lock) {
            return no(why);
        }
        // As Google does it: the look of the letter before, or of the one after at the start.
        let near = end.checked_sub(1).or(Some(end));
        let near = near.and_then(|at| par.units.get(at));
        let look = near.map_or(0, |unit| unit.look);
        // Only what is typed inside of a link belongs to it.
        let link = |at: Option<usize>| par.units.get(at?).and_then(|unit| unit.link);
        let link = link(start.checked_sub(1)).filter(|own| link(Some(end)) == Some(*own));
        let units = new.chars().map(|letter| Unit {
            letter,
            size: letter.len_utf16() as u32,
            look,
            link,
            lock: None,
            fresh: true,
        });
        let (from, to) = (spot.start + par.offset(start), spot.start + par.offset(end));
        par.units.splice(start..end, units.collect::<Vec<_>>());
        par.touched = true;
        // First the new text behind the old one, so that it looks like it.
        if !new.is_empty() {
            self.insert(to, &new.replace('\n', &BREAK.to_string()));
        }
        if from < to {
            self.delete(from, to);
        }
        Ok(())
    }

    fn format_text(
        &mut self,
        paragraph: usize,
        seen: &str,
        (start, end): (usize, usize),
        format: &TextFormat,
        clear: bool,
    ) -> Result<(), Refusal> {
        let (style, fields) = style_json(format)?;
        let (spot, par) = self.paragraph(paragraph, seen)?;
        let Some(units) = par.units.get(start..end) else {
            return no(PLACE);
        };
        if units.is_empty() || (fields.is_empty() && !clear) {
            return Ok(());
        }
        if let Some(why) = units.iter().find_map(|unit| unit.lock) {
            return no(why);
        }
        let looks: Vec<u32> = units.iter().map(|unit| unit.look).collect();
        let (from, to) = (spot.start + par.offset(start), spot.start + par.offset(end));
        par.touched = true;
        let mut made = Vec::with_capacity(looks.len());
        let mut last = None;
        for look in looks {
            let new = match last {
                Some((old, new)) if old == look => new,
                _ => {
                    let old = self.tab.looks.get(look as usize).cloned();
                    self.look(with(old.unwrap_or_default(), format, clear))
                }
            };
            last = Some((look, new));
            made.push(new);
        }
        let (nodes, at) = siblings(&mut self.tab.body, &spot.path)?;
        if let Some(Node::Paragraph(par)) = nodes.get_mut(at) {
            for (unit, look) in par.units[start..end].iter_mut().zip(made) {
                unit.look = look;
            }
        }
        let range = self.range(from, to);
        if clear {
            // Naming a field without a value takes it away.
            let all = "bold,italic,underline,strikethrough,fontSize,foregroundColor,\
                       weightedFontFamily";
            let request = json!({"range": range, "textStyle": {}, "fields": all});
            self.ask("updateTextStyle", request);
        }
        if !fields.is_empty() {
            let request = json!({"range": range, "textStyle": style, "fields": fields.join(",")});
            self.ask("updateTextStyle", request);
        }
        Ok(())
    }

    /// As in a Word file: a link in which the part is changes as a whole, and those that go do so
    /// as a whole too.
    fn link(
        &mut self,
        paragraph: usize,
        seen: &str,
        (start, end): (usize, usize),
        target: &str,
    ) -> Result<(), Refusal> {
        let gone = target.is_empty();
        if !gone && !is_address(target) {
            return no("a link leads to https://, http:// or mailto:");
        }
        let (_, par) = self.paragraph(paragraph, seen)?;
        if start >= end || end > par.units.len() {
            return no(PLACE);
        }
        let link = |at: usize| par.units[at].link;
        // Each link that the part touches, from its beginning to its end.
        let mut parts: Vec<Range<usize>> = Vec::new();
        for at in 0..par.units.len() {
            match parts.last_mut() {
                _ if link(at).is_none() => {}
                Some(last) if last.end == at && link(last.start) == link(at) => last.end = at + 1,
                _ => parts.push(at..at + 1),
            }
        }
        parts.retain(|part| part.start < end && start < part.end);
        let is_new = parts.is_empty();
        let inside = matches!(parts.as_slice(), [one] if one.start <= start && end <= one.end);
        match (is_new, gone) {
            (true, true) => return no("no link is there"),
            (true, false) => parts.push(start..end),
            (false, false) if !inside => return no("a part of that text is a link already"),
            (false, _) => {}
        }
        let look = TextFormat {
            underline: Some(true),
            color: Some("0563c1".into()),
            ..TextFormat::default()
        };
        let (mut style, mut fields) = match (is_new, gone) {
            (true, _) => style_json(&look)?,
            // Naming a field without a value takes it away.
            (_, true) => (json!({}), vec!["underline", "foregroundColor"]),
            _ => (json!({}), vec![]),
        };
        if !gone {
            style["link"] = json!({"url": target});
        }
        fields.push("link");
        let fields = fields.join(",");
        let link = (!gone).then(|| linked(&mut self.tab.links, target));
        for part in parts {
            let (spot, par) = self.paragraph(paragraph, seen)?;
            let units = &par.units[part.clone()];
            if let Some(why) = units.iter().find_map(|unit| unit.lock) {
                return no(why);
            }
            let looks: Vec<u32> = units.iter().map(|unit| unit.look).collect();
            let from = spot.start + par.offset(part.start);
            let to = spot.start + par.offset(part.end);
            let looks = looks.into_iter().map(|old| {
                let old = self.tab.looks.get(old as usize).cloned();
                let old = old.unwrap_or_default();
                self.look(match (is_new, gone) {
                    (true, _) => with(old, &look, false),
                    (_, true) => TextFormat {
                        underline: None,
                        color: None,
                        ..old
                    },
                    _ => old,
                })
            });
            let looks: Vec<u32> = looks.collect();
            let (_, par) = self.paragraph(paragraph, seen)?;
            par.touched = true;
            for (unit, look) in par.units[part].iter_mut().zip(looks) {
                (unit.look, unit.link) = (look, link);
            }
            let range = self.range(from, to);
            let request = json!({"range": range, "textStyle": &style, "fields": &fields});
            self.ask("updateTextStyle", request);
        }
        Ok(())
    }

    fn format_paragraph(
        &mut self,
        paragraph: usize,
        seen: &str,
        style: Option<&str>,
        align: Option<Align>,
        (list, no_list): (Option<ListItem>, bool),
    ) -> Result<(), Refusal> {
        let style = style.map(|id| if id.is_empty() { NORMAL } else { id });
        if let Some(id) = style
            && !self.tab.styles.iter().any(|known| known.id == id)
        {
            return no("the document has no such style");
        }
        if list.is_some_and(|list| list.level > LEVELS) {
            return no("a list has at most nine levels");
        }
        let (spot, par) = self.paragraph(paragraph, seen)?;
        // Google would take tabs in front for a level of the list.
        let front = match list {
            Some(_) => par
                .units
                .iter()
                .take_while(|unit| unit.letter == '\t')
                .count(),
            None => 0,
        };
        if let Some(why) = par.units[..front].iter().find_map(|unit| unit.lock) {
            return no(why);
        }
        par.units.drain(..front);
        let (start, mut end) = (spot.start, spot.start + par.size());
        let was = par.list;
        par.touched = true;
        let (mut set, mut fields) = (Map::new(), Vec::new());
        if let Some(id) = style {
            par.style = Some(id.to_owned());
            set.insert("namedStyleType".into(), id.into());
            fields.push("namedStyleType");
        }
        if let Some(align) = align {
            par.align = Some(align);
            let name = match (align, par.right_to_left) {
                (Align::Left, false) | (Align::Right, true) => "START",
                (Align::Right, false) | (Align::Left, true) => "END",
                (Align::Center, _) => "CENTER",
                (Align::Justify, _) => "JUSTIFIED",
            };
            set.insert("alignment".into(), name.into());
            fields.push("alignment");
        }
        if no_list {
            par.list = None;
        }
        if let Some(list) = list {
            par.list = Some(list);
        }
        if front > 0 {
            self.delete(start, start + front as u32);
        }
        if !fields.is_empty() {
            let range = self.range(start, end);
            let request =
                json!({"range": range, "paragraphStyle": set, "fields": fields.join(",")});
            self.ask("updateParagraphStyle", request);
        }
        if was.is_some() && (no_list || list.is_some()) {
            let range = self.range(start, end);
            self.ask("deleteParagraphBullets", json!({"range": range}));
            // Google leaves the paragraph where it stood, as if it still had a bullet.
            let request = json!({"range": range, "paragraphStyle": {},
                "fields": "indentStart,indentFirstLine"});
            self.ask("updateParagraphStyle", request);
        }
        if let Some(list) = list {
            // Google counts the tabs in front for the level, and takes them away.
            if list.level > 0 {
                self.insert(start, &"\t".repeat(list.level.into()));
                end += u32::from(list.level);
            }
            let preset = match list.kind {
                ListKind::Bullet => "BULLET_DISC_CIRCLE_SQUARE",
                ListKind::Number => "NUMBERED_DECIMAL_ALPHA_ROMAN",
                ListKind::Check => "BULLET_CHECKBOX",
            };
            let range = self.range(start, end);
            let request = json!({"range": range, "bulletPreset": preset});
            self.ask("createParagraphBullets", request);
        }
        Ok(())
    }

    fn split(&mut self, paragraph: usize, seen: &str, at: usize) -> Result<(), Refusal> {
        let (spot, par) = self.paragraph(paragraph, seen)?;
        if at > par.units.len() {
            return no(PLACE);
        }
        let place = spot.start + par.offset(at);
        par.touched = true;
        let mut second = par.clone();
        second.units = par.units.split_off(at);
        let (nodes, index) = siblings(&mut self.tab.body, &spot.path)?;
        nodes.insert(index + 1, Node::Paragraph(second));
        self.insert(place, "\n");
        Ok(())
    }

    fn join(&mut self, paragraph: usize, seen: &str) -> Result<(), Refusal> {
        let (spot, _) = self.paragraph(paragraph, seen)?;
        let (nodes, at) = siblings(&mut self.tab.body, &spot.path)?;
        let next = match nodes.get(at + 1) {
            Some(Node::Paragraph(next)) => next.clone(),
            _ => return no("no paragraph follows it"),
        };
        if let Some(why) = next.closed {
            return no(why);
        }
        nodes.remove(at + 1);
        let Some(Node::Paragraph(par)) = nodes.get_mut(at) else {
            return no(PLACE);
        };
        let end = spot.start + par.offset(par.units.len());
        par.units.extend(next.units);
        par.touched = true;
        self.delete(end, end + 1);
        Ok(())
    }

    fn remove(&mut self, paragraph: usize, seen: &str) -> Result<(), Refusal> {
        let (spot, par) = self.paragraph(paragraph, seen)?;
        if par.holds {
            return no(HOLDS);
        }
        let waits = |unit: &Unit| unit.lock.filter(|_| unit.letter != super::doc::OBJECT);
        if let Some(why) = par.units.iter().find_map(waits) {
            return no(why);
        }
        let (start, end) = (spot.start, spot.start + par.size());
        let (nodes, at) = siblings(&mut self.tab.body, &spot.path)?;
        let before = at.checked_sub(1).and_then(|at| nodes.get(at));
        let after = nodes.get(at + 1);
        let (from, to) = match (before, after) {
            (_, Some(Node::Paragraph(_))) => (start, end),
            // Its own line end has to stay, so the one before it goes.
            (Some(Node::Paragraph(_)), None) => (start - 1, end - 1),
            (_, None) => return no(LAST),
            (_, Some(_)) => return no(BEFORE_TABLE),
        };
        nodes.remove(at);
        self.delete(from, to);
        Ok(())
    }

    fn insert_table(
        &mut self,
        paragraph: usize,
        seen: &str,
        rows: usize,
        columns: usize,
    ) -> Result<(), Refusal> {
        if rows == 0 || columns == 0 || columns > COLUMNS || rows.saturating_mul(columns) > CELLS {
            return no("a table has 1 to 20 columns and at most 2,000 cells");
        }
        let (spot, par) = self.paragraph(paragraph, seen)?;
        let end = spot.start + par.offset(par.units.len());
        par.touched = true;
        // Google breaks the paragraph where the table goes, and it goes at its end.
        let mut rest = par.clone();
        rest.units.clear();
        let grid = Grid {
            rows: vec![(0..columns).map(|_| empty()).collect(); rows],
            columns,
            uneven: false,
        };
        let (nodes, at) = siblings(&mut self.tab.body, &spot.path)?;
        nodes.splice(at + 1..at + 1, [Node::Table(grid), Node::Paragraph(rest)]);
        let location = self.location(end);
        let request = json!({"location": location, "rows": rows, "columns": columns});
        self.ask("insertTable", request);
        Ok(())
    }

    fn grid(&mut self, table: usize) -> Result<(u32, &mut Grid), Refusal> {
        let spot = spot(&self.tab.body, What::Table, table)?;
        let (nodes, at) = siblings(&mut self.tab.body, &spot.path)?;
        match nodes.get_mut(at) {
            Some(Node::Table(grid)) if grid.uneven => no(UNEVEN),
            Some(Node::Table(grid)) => Ok((spot.start, grid)),
            _ => no(PLACE),
        }
    }

    fn cell(&self, table: u32, row: usize, column: usize) -> Value {
        let start = self.location(table);
        json!({"tableStartLocation": start, "rowIndex": row, "columnIndex": column})
    }

    fn row(&mut self, table: usize, seen: usize, row: usize, add: bool) -> Result<(), Refusal> {
        let (start, grid) = self.grid(table)?;
        if grid.rows.len() != seen {
            return no(SEEN);
        }
        if row > seen || (!add && row == seen) {
            return no(PLACE);
        }
        if !add && seen == 1 {
            return no("a table has to keep one row");
        }
        if add {
            if (seen + 1).saturating_mul(grid.columns) > CELLS {
                return no("a table has at most 2,000 cells");
            }
            let cells = (0..grid.columns).map(|_| empty()).collect();
            grid.rows.insert(row, cells);
            let cell = self.cell(start, row.saturating_sub(1), 0);
            let request = json!({"tableCellLocation": cell, "insertBelow": row > 0});
            self.ask("insertTableRow", request);
        } else {
            if grid.rows[row].iter().any(holds) {
                return no(HOLDS);
            }
            grid.rows.remove(row);
            let cell = self.cell(start, row, 0);
            self.ask("deleteTableRow", json!({"tableCellLocation": cell}));
        }
        Ok(())
    }

    fn column(
        &mut self,
        table: usize,
        seen: usize,
        column: usize,
        add: bool,
    ) -> Result<(), Refusal> {
        let (start, grid) = self.grid(table)?;
        if grid.columns != seen {
            return no(SEEN);
        }
        if column > seen || (!add && column == seen) {
            return no(PLACE);
        }
        if !add && seen == 1 {
            return no("a table has to keep one column");
        }
        if add {
            if seen >= COLUMNS || grid.rows.len().saturating_mul(seen + 1) > CELLS {
                return no("a table has at most 20 columns and 2,000 cells");
            }
            for row in &mut grid.rows {
                row.insert(column, empty());
            }
            grid.columns += 1;
            let cell = self.cell(start, 0, column.saturating_sub(1));
            let request = json!({"tableCellLocation": cell, "insertRight": column > 0});
            self.ask("insertTableColumn", request);
        } else {
            if grid.rows.iter().any(|row| holds(&row[column])) {
                return no(HOLDS);
            }
            for row in &mut grid.rows {
                row.remove(column);
            }
            grid.columns -= 1;
            let cell = self.cell(start, 0, column);
            self.ask("deleteTableColumn", json!({"tableCellLocation": cell}));
        }
        Ok(())
    }

    /// Takes away the names that earlier edits left. First, because a step can remove what
    /// one is on, and naming it then would be an error.
    pub fn clear(&mut self, stale: &[String]) {
        for id in stale {
            self.ask("deleteNamedRange", json!({"namedRangeId": id}));
        }
    }

    /// Leaves a name in the document that says which edit this was. Last, so that no step
    /// can remove it.
    pub fn mark(&mut self, name: &str) -> Result<(), Refusal> {
        let mut at = 0;
        for node in &self.tab.body {
            if let Node::Paragraph(par) = node {
                let size = par.units.first().map_or(1, |unit| unit.size);
                let range = self.range(at, at + size.max(1));
                self.ask("createNamedRange", json!({"name": name, "range": range}));
                return Ok(());
            }
            at += node.size();
        }
        no(PLACE)
    }
}

/// Whether pictures hang on anything in the cell that aren't shown here.
fn holds(cell: &Cell) -> bool {
    cell.body.iter().any(|node| match node {
        Node::Paragraph(par) => par.holds,
        Node::Table(grid) => grid.rows.iter().flatten().any(holds),
        Node::Fixed(_) => false,
    })
}

/// A cell as Google makes it.
fn empty() -> Cell {
    Cell {
        across: 1,
        body: vec![Node::Paragraph(Par {
            style: Some(NORMAL.into()),
            touched: true,
            ..Par::default()
        })],
        ..Cell::default()
    }
}
