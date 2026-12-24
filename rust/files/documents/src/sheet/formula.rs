//! What a formula refers to, found from its tokens. This is not an evaluator:
//! it only has to name every cell the result could read, or say it can't.

use super::{
    address::{self, MAX_COL, MAX_ROW, Rect},
    functions,
    lexer::{Kind, Token, lex},
};
use std::ops::Range;

/// One end of a reference. A missing half is a whole column or row.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Corner {
    pub col: Option<(u32, bool)>,
    pub row: Option<(u32, bool)>,
}

impl Corner {
    fn parse(text: &str) -> Option<Self> {
        let (col_fixed, rest) = match text.strip_prefix('$') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let letters = rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        let (letters, rest) = rest.split_at(letters);
        let (row_fixed, digits) = match rest.strip_prefix('$') {
            Some(digits) => (true, digits),
            None => (false, rest),
        };
        let col = match letters {
            "" => None,
            _ => Some((address::column(letters)?, col_fixed)),
        };
        // `$7` reads as a fixed row with no column.
        let row_fixed = row_fixed || (letters.is_empty() && col_fixed);
        let row = match digits {
            "" if !row_fixed => None,
            _ => Some((address::row(digits)?, row_fixed)),
        };
        (col.is_some() || row.is_some()).then_some(Self { col, row })
    }

    fn is_cell(&self) -> bool {
        self.col.is_some() && self.row.is_some()
    }

    fn same_shape(&self, other: &Self) -> bool {
        self.col.is_some() == other.col.is_some() && self.row.is_some() == other.row.is_some()
    }

    pub fn relative(&self) -> bool {
        self.col.is_some_and(|c| !c.1) || self.row.is_some_and(|r| !r.1)
    }

    /// Written again `rows` down and `cols` across, as a shared formula means it.
    fn shifted(&self, rows: i64, cols: i64) -> Option<String> {
        let shift = |(value, fixed): (u32, bool), by: i64, max: u32| {
            let moved = i64::from(value) + if fixed { 0 } else { by };
            let moved = u32::try_from(moved)
                .ok()
                .filter(|v| (1..=max).contains(v))?;
            Some((moved, if fixed { "$" } else { "" }))
        };
        let mut made = String::new();
        if let Some(col) = self.col {
            let (col, fixed) = shift(col, cols, MAX_COL)?;
            made = format!("{fixed}{}", address::letters(col));
        }
        if let Some(row) = self.row {
            let (row, fixed) = shift(row, rows, MAX_ROW)?;
            made = format!("{made}{fixed}{row}");
        }
        Some(made)
    }
}

#[derive(Debug)]
pub(crate) struct Area {
    /// A sheet, or the first and last of a span of sheets.
    pub sheets: Option<(String, Option<String>)>,
    pub from: Corner,
    pub to: Corner,
}

impl Area {
    pub fn rect(&self) -> Rect {
        let pair = |a: Option<(u32, bool)>, b: Option<(u32, bool)>, max| match (a, b) {
            (Some(a), Some(b)) => (a.0.min(b.0), a.0.max(b.0)),
            _ => (1, max),
        };
        let (top, bottom) = pair(self.from.row, self.to.row, MAX_ROW);
        let (left, right) = pair(self.from.col, self.to.col, MAX_COL);
        Rect {
            top,
            left,
            bottom,
            right,
        }
    }
}

#[derive(Debug)]
pub(crate) enum Item {
    Area(Area),
    Name {
        sheet: Option<String>,
        name: String,
    },
    /// A structured reference; no table name means the one holding the cell.
    Table {
        table: Option<String>,
        spec: String,
    },
    /// A call, and where its name stands among the tokens.
    Call {
        name: String,
        token: usize,
    },
}

/// The tokens of a formula without its blanks.
pub(crate) fn tokens(formula: &str) -> Option<Vec<Token<'_>>> {
    let mut found = lex(formula)?;
    found.retain(|t| t.kind != Kind::Space);
    Some(found)
}

struct Scan<'a> {
    tokens: &'a [Token<'a>],
    at: usize,
    found: Vec<Item>,
}

fn unquoted(text: &str) -> String {
    match text.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')) {
        Some(inside) => inside.replace("''", "'"),
        None => text.to_owned(),
    }
}

type Sheets = Option<(String, Option<String>)>;

impl<'a> Scan<'a> {
    fn peek(&self, ahead: usize) -> Option<&'a Token<'a>> {
        self.tokens.get(self.at + ahead)
    }

    fn punct(&self, ahead: usize, text: &str) -> bool {
        self.peek(ahead)
            .is_some_and(|t| t.kind == Kind::Punct && t.text == text)
    }

    /// Whether the token `ahead` starts right where the one before it ends.
    fn tight(&self, ahead: usize) -> bool {
        let before = self.peek(ahead - 1);
        let found = self.peek(ahead);
        before
            .zip(found)
            .is_some_and(|(a, b)| a.at + a.text.len() == b.at)
    }

    /// `Sheet!`, `'A sheet'!` or `First:Last!`. None for an external workbook.
    fn prefix(&mut self) -> Option<Sheets> {
        let Some(first) = self.peek(0) else {
            return Some(None);
        };
        let named = matches!(first.kind, Kind::Word | Kind::Quoted);
        if named && self.punct(1, "!") {
            let text = unquoted(first.text);
            if text.contains('[') {
                return None;
            }
            self.at += 2;
            return Some(Some(match text.split_once(':') {
                Some((a, b)) => (a.to_owned(), Some(b.to_owned())),
                None => (text, None),
            }));
        }
        let last = self.peek(2).filter(|t| t.kind == Kind::Word);
        if first.kind == Kind::Word && self.punct(1, ":") && self.punct(3, "!") {
            let sheets = (first.text.to_owned(), Some(last?.text.to_owned()));
            self.at += 4;
            return Some(Some(sheets));
        }
        Some(None)
    }

    fn corner(&self, ahead: usize) -> Option<Corner> {
        let token = self.peek(ahead)?;
        if !matches!(token.kind, Kind::Word | Kind::Number) {
            return None;
        }
        // A function such as LOG10 reads like a cell.
        if self.punct(ahead + 1, "(") || self.punct(ahead + 1, "!") {
            return None;
        }
        Corner::parse(token.text)
    }

    /// A cell, or two corners of the same shape.
    fn area(&mut self, sheets: &Sheets) -> Option<Area> {
        let from = self.corner(0)?;
        let second = self.punct(1, ":").then(|| self.corner(2)).flatten();
        if let Some(to) = second.filter(|to| to.same_shape(&from)) {
            self.at += 3;
            return Some(Area {
                sheets: sheets.clone(),
                from,
                to,
            });
        }
        // A lone column or row is a name or a number, not a reference.
        from.is_cell().then(|| {
            self.at += 1;
            Area {
                sheets: sheets.clone(),
                from,
                to: from,
            }
        })
    }

    fn word(&mut self, token: &Token, sheets: Sheets) -> Option<()> {
        if self.punct(1, "(") && self.tight(1) {
            let name = token.text.to_owned();
            self.found.push(Item::Call {
                name,
                token: self.at,
            });
            self.at += 1;
            return sheets.is_none().then_some(());
        }
        if self.peek(1).is_some_and(|t| t.kind == Kind::Bracket) && self.tight(1) {
            self.found.push(Item::Table {
                table: Some(token.text.to_owned()),
                spec: self.peek(1)?.text.to_owned(),
            });
            self.at += 2;
            return sheets.is_none().then_some(());
        }
        if let Some(area) = self.area(&sheets) {
            self.found.push(Item::Area(area));
            return Some(());
        }
        self.at += 1;
        if token.kind == Kind::Number {
            return sheets.is_none().then_some(());
        }
        let constant = ["TRUE", "FALSE"]
            .iter()
            .any(|b| token.text.eq_ignore_ascii_case(b));
        if !constant || sheets.is_some() {
            let sheet = match sheets {
                Some((_, Some(_))) => return None,
                other => other.map(|s| s.0),
            };
            let name = token.text.to_owned();
            self.found.push(Item::Name { sheet, name });
        }
        Some(())
    }

    fn step(&mut self) -> Option<()> {
        let token = self.peek(0)?;
        if token.kind == Kind::Bracket {
            // Followed by a name or `!`, it names another workbook.
            let outside = self.tight_exists(1)
                && self
                    .peek(1)
                    .is_some_and(|t| t.kind != Kind::Punct || t.text == "!");
            let spec = token.text.to_owned();
            self.found.push(Item::Table { table: None, spec });
            self.at += 1;
            return (!outside).then_some(());
        }
        let sheets = self.prefix()?;
        let token = self.peek(0)?;
        match token.kind {
            Kind::Word | Kind::Number => self.word(token, sheets),
            Kind::Error => {
                self.at += 1;
                Some(())
            }
            // A `:` that no pair of corners took joins things this can't size;
            // `#` and `@` take their meaning from the calculation.
            Kind::Punct if matches!(token.text, ":" | "#" | "@" | "!") => None,
            _ => {
                self.at += 1;
                sheets.is_none().then_some(())
            }
        }
    }

    fn tight_exists(&self, ahead: usize) -> bool {
        self.peek(ahead).is_some() && self.tight(ahead)
    }
}

/// Everything a formula refers to. None if it holds something not understood.
pub(crate) fn scan(tokens: &[Token]) -> Option<Vec<Item>> {
    let mut scan = Scan {
        tokens,
        at: 0,
        found: Vec::new(),
    };
    while scan.at < tokens.len() {
        scan.step()?;
    }
    Some(scan.found)
}

/// The tokens of each argument of the call whose name is at `name`.
pub(crate) fn arguments(tokens: &[Token], name: usize) -> Option<Vec<Range<usize>>> {
    let (mut depth, mut start) = (0usize, name + 2);
    let mut found = Vec::new();
    for (at, token) in tokens.iter().enumerate().skip(name + 1) {
        match (token.kind, token.text) {
            (Kind::Punct, "(" | "{") => depth += 1,
            (Kind::Punct, ")" | "}") => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    found.push(start..at);
                    return Some(found);
                }
            }
            (Kind::Punct, ",") if depth == 1 => {
                found.push(start..at);
                start = at + 1;
            }
            _ => {}
        }
    }
    None
}

/// Whether a name is one the workbook defines.
pub(crate) type Defined<'a> = &'a dyn Fn(&str) -> bool;

fn adjoins(before: &Token, after: &Token) -> bool {
    before.at + before.text.len() == after.at
}

/// The corner at `at` if it is certainly part of a reference, `Some(None)` if
/// the token certainly isn't one, and None if it could be read either way.
fn referred(tokens: &[Token], at: usize, defined: Defined) -> Option<Option<Corner>> {
    let Some(token) = tokens.get(at) else {
        return Some(None);
    };
    let worded = matches!(token.kind, Kind::Word | Kind::Number);
    let Some(corner) = Corner::parse(token.text).filter(|_| worded) else {
        return Some(None);
    };
    let text = |i: usize| tokens.get(i).map_or("", |t| t.text);
    match tokens.get(at + 1) {
        // `LOG10(`; with a blank it could be a cell before a bracketed one.
        Some(next) if next.text == "(" => {
            let call = adjoins(token, next) && functions::writable(token.text).is_some();
            return call.then_some(None);
        }
        // A sheet that looks like a cell, or a table that does.
        Some(next) if next.text == "!" || next.kind == Kind::Bracket => return None,
        // One end of a span of sheets, or of a range that names a sheet.
        Some(next) if next.text == ":" && text(at + 3) == "!" => return None,
        _ => {}
    }
    (!defined(token.text)).then_some(Some(corner))
}

/// The corners of the reference starting at `at`, with where each stands, and
/// the next place to look.
fn reference(
    tokens: &[Token],
    at: usize,
    defined: Defined,
) -> Option<(Vec<(usize, Corner)>, usize)> {
    let Some(corner) = referred(tokens, at, defined)? else {
        return Some((Vec::new(), at + 1));
    };
    let colon = |i: usize| tokens.get(i).is_some_and(|t| t.text == ":");
    let other = match colon(at + 1) {
        true => referred(tokens, at + 2, defined)?,
        false => None,
    };
    if let Some(other) = other.filter(|other| other.same_shape(&corner)) {
        return Some((vec![(at, corner), (at + 2, other)], at + 3));
    }
    if corner.is_cell() {
        return Some((vec![(at, corner)], at + 1));
    }
    // A lone column or row is a name or a number, unless a range takes it.
    let ranged = colon(at + 1) || (at > 0 && colon(at - 1));
    (!ranged).then_some((Vec::new(), at + 1))
}

/// Whether every `:` touches what is on both sides; a blank there could also be
/// the operator that intersects.
fn tight_ranges(tokens: &[Token]) -> bool {
    tokens
        .windows(3)
        .all(|w| w[1].text != ":" || (adjoins(&w[0], &w[1]) && adjoins(&w[1], &w[2])))
}

/// The master's formula as the cell `rows` down and `cols` across holds it.
/// Only the corners of references move, so whatever stands around them is
/// copied. None wherever a token could be read two ways, or a reference would
/// leave the sheet.
pub(crate) fn translate(formula: &str, rows: i64, cols: i64, defined: Defined) -> Option<String> {
    let tokens = tokens(formula)?;
    if !tight_ranges(&tokens) {
        return None;
    }
    let (mut made, mut copied, mut at) = (String::new(), 0, 0);
    while at < tokens.len() {
        let (corners, next) = reference(&tokens, at, defined)?;
        for (place, corner) in corners {
            let token = &tokens[place];
            made.push_str(formula.get(copied..token.at)?);
            made.push_str(&corner.shifted(rows, cols)?);
            copied = token.at + token.text.len();
        }
        at = next;
    }
    made.push_str(&formula[copied..]);
    Some(made)
}
