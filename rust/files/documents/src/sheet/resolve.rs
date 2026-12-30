//! The cells a formula could read, through defined names, table references and
//! spans of sheets. `None` means it can't be said, and the formula is then
//! taken to depend on every edit.

use super::{
    address::{MAX_COL, MAX_ROW, Rect},
    book::{Book, Table},
    coded,
    formula::{self, Area, Item},
    functions,
    lexer::Token,
    structured,
};
use std::{collections::HashMap, rc::Rc};

pub(crate) type Refs = Vec<(usize, Rect)>;

/// The cell a formula belongs to. A defined name or a chart has none.
pub(crate) type Home = Option<(usize, u32, u32)>;

const DEEPEST: usize = 16;
/// Far past what Excel writes. A longer formula is not read.
const LONGEST: usize = 16 * 1024;

pub(crate) struct Resolver<'a> {
    book: &'a Book,
    tables: &'a [Table],
    sheets: HashMap<String, usize>,
    by_name: HashMap<(Option<usize>, String), usize>,
    by_table: HashMap<String, usize>,
    /// What each defined name reads; None while it is being worked out.
    memo: HashMap<usize, Option<Rc<Refs>>>,
    /// References still to be followed. At none, nothing more resolves.
    left: usize,
    /// Whether functions such as `TODAY` count as reading nothing. Their result still changes.
    pub is_free: bool,
    /// Whether anything went through a name or a table since this was set back.
    pub is_named: bool,
}

impl<'a> Resolver<'a> {
    pub fn new(book: &'a Book, tables: &'a [Table], budget: usize) -> Self {
        let sheets = book.sheets.iter().enumerate();
        let names = book.names.iter().enumerate();
        let by_table = tables.iter().enumerate();
        Self {
            book,
            tables,
            sheets: sheets.map(|(i, s)| (s.name.to_lowercase(), i)).collect(),
            by_name: names
                .map(|(i, n)| ((n.sheet, n.name.to_lowercase()), i))
                .collect(),
            by_table: by_table.map(|(i, t)| (t.name.to_lowercase(), i)).collect(),
            memo: HashMap::new(),
            left: budget,
            is_free: false,
            is_named: false,
        }
    }

    pub fn sheet(&self, name: &str) -> Option<usize> {
        self.sheets.get(&name.to_lowercase()).copied()
    }

    /// Whether a name is defined where `sheet` would see it.
    pub fn defines(&self, sheet: usize, name: &str) -> bool {
        let name = name.to_lowercase();
        let local = self.by_name.contains_key(&(Some(sheet), name.clone()));
        local || self.by_table.contains_key(&name) || self.by_name.contains_key(&(None, name))
    }

    fn spend(&mut self, count: usize) -> Option<()> {
        self.left = self.left.checked_sub(count)?;
        Some(())
    }

    /// The sheets a prefix stands for, or the formula's own.
    fn span(&self, area: &Area, home: Home) -> Option<(usize, usize)> {
        let Some((first, last)) = &area.sheets else {
            return home.map(|h| (h.0, h.0));
        };
        let first = self.sheet(first)?;
        let last = match last {
            Some(last) => self.sheet(last)?,
            None => first,
        };
        Some((first.min(last), first.max(last)))
    }

    fn area(&mut self, area: &Area, home: Home, out: &mut Refs) -> Option<()> {
        let (first, last) = self.span(area, home)?;
        // A name's relative corner moves with whichever cell uses it.
        if home.is_none() && (area.from.relative() || area.to.relative()) {
            return None;
        }
        self.spend(last - first + 1)?;
        out.extend((first..=last).map(|sheet| (sheet, area.rect())));
        Some(())
    }

    fn name(
        &mut self,
        sheet: Option<usize>,
        name: &str,
        out: &mut Refs,
        depth: usize,
    ) -> Option<()> {
        self.is_named = true;
        let lower = name.to_lowercase();
        let local = sheet.and_then(|s| self.by_name.get(&(Some(s), lower.clone())));
        let found = local.or_else(|| self.by_name.get(&(None, lower.clone())));
        let Some(&index) = found else {
            let table = &self.tables[*self.by_table.get(&lower)?];
            out.push((table.sheet, table.area));
            return self.spend(1);
        };
        let refs = self.defined(index, depth)?;
        self.spend(refs.len())?;
        out.extend_from_slice(&refs);
        Some(())
    }

    fn defined(&mut self, index: usize, depth: usize) -> Option<Rc<Refs>> {
        if let Some(known) = self.memo.get(&index) {
            return known.clone();
        }
        // Left as unknown if the name leads back to itself.
        self.memo.insert(index, None);
        let book = self.book;
        let name = &book.names[index];
        if name.formula.len() > LONGEST || coded(&name.formula) {
            return None;
        }
        let tokens = formula::tokens(&name.formula)?;
        let found = self.follow(&tokens, None, name.sheet, depth + 1)?;
        let found = Rc::new(found);
        self.memo.insert(index, Some(found.clone()));
        Some(found)
    }

    fn table(&mut self, table: Option<&str>, spec: &str, home: Home, out: &mut Refs) -> Option<()> {
        self.is_named = true;
        let found = match table {
            Some(name) => &self.tables[*self.by_table.get(&name.to_lowercase())?],
            None => {
                let (sheet, row, col) = home?;
                self.spend(self.tables.len() / 16)?;
                let holds = |t: &&Table| t.sheet == sheet && t.area.holds(row, col);
                self.tables.iter().find(holds)?
            }
        };
        self.spend(1 + found.columns.len() / 16)?;
        out.push((found.sheet, columns(found, spec)));
        Some(())
    }

    /// SUMIF and AVERAGEIF read their third argument at the size of their
    /// first, however small it is written. LOOKUP may read its third at the
    /// length of its second, down or across.
    fn stretched(
        &mut self,
        tokens: &[Token],
        call: usize,
        lookup: bool,
        home: Home,
        out: &mut Refs,
    ) -> Option<()> {
        // Finding the arguments reads on through the formula.
        self.spend(tokens.len() / 32)?;
        let arguments = formula::arguments(tokens, call)?;
        let Some(third) = arguments.get(2) else {
            return Some(());
        };
        let single = |range: &std::ops::Range<usize>| {
            let mut found = formula::scan(tokens.get(range.clone())?)?;
            match (found.pop(), found.pop()) {
                (Some(Item::Area(area)), None) => Some(area),
                _ => None,
            }
        };
        let size = single(&arguments[usize::from(lookup)])?.rect();
        let (down, across) = (size.bottom - size.top, size.right - size.left);
        let longest = down.max(across);
        let shapes: &[(u32, u32)] = if lookup {
            &[(longest, 0), (0, longest)]
        } else {
            &[(down, across)]
        };
        let start = single(third)?;
        let at = start.rect();
        let (first, last) = self.span(&start, home)?;
        self.spend((last - first + 1) * shapes.len())?;
        for &(down, across) in shapes {
            let area = Rect {
                top: at.top,
                left: at.left,
                bottom: (at.top + down).min(MAX_ROW).max(at.bottom),
                right: (at.left + across).min(MAX_COL).max(at.right),
            };
            out.extend((first..=last).map(|sheet| (sheet, area)));
        }
        Some(())
    }

    /// `scope` is the sheet whose local names an unqualified name can mean.
    fn follow(
        &mut self,
        tokens: &[Token],
        home: Home,
        scope: Option<usize>,
        depth: usize,
    ) -> Option<Refs> {
        // No text is not a formula that reads nothing.
        if depth > DEEPEST || tokens.is_empty() {
            return None;
        }
        let mut out = Vec::new();
        for item in formula::scan(tokens)? {
            match item {
                Item::Area(area) => self.area(&area, home, &mut out)?,
                Item::Name { sheet, name } => {
                    let scope = match sheet {
                        Some(sheet) => Some(self.sheet(&sheet)?),
                        None => scope,
                    };
                    self.name(scope, &name, &mut out, depth)?;
                }
                Item::Table { table, spec } => {
                    self.table(table.as_deref(), &spec, home, &mut out)?;
                }
                Item::Call { name, token } => {
                    let is_free = self.is_free && functions::reads_nothing(&name);
                    let is_more = self.is_free && functions::reads_more(&name);
                    if is_more || !is_free && !functions::pure(&name) {
                        return None;
                    }
                    let upper = name.to_ascii_uppercase();
                    if matches!(&*upper, "SUMIF" | "AVERAGEIF" | "LOOKUP") {
                        let lookup = upper == "LOOKUP";
                        self.stretched(tokens, token, lookup, home, &mut out)?;
                    }
                }
            }
        }
        Some(out)
    }

    pub fn resolve(&mut self, formula: &str, home: Home) -> Option<Refs> {
        if self.left == 0 || formula.len() > LONGEST || coded(formula) {
            return None;
        }
        let tokens = formula::tokens(formula)?;
        self.follow(&tokens, home, home.map(|h| h.0), 0)
    }
}

/// The columns a structured reference names, over all the table's rows. Rows
/// are not narrowed: the whole table is never too little. Neither is it where a
/// name could mean more than one column.
fn columns(table: &Table, spec: &str) -> Rect {
    let plain = |name: &str| name.trim().to_lowercase();
    let only = |name: &String| {
        let wanted = plain(name);
        let listed = table.columns.iter().enumerate();
        let mut found = listed.filter(|(_, column)| plain(column) == wanted);
        let first = found.next()?.0 as u32;
        found.next().is_none().then_some(table.area.left + first)
    };
    let named = structured::columns(spec);
    let found = named.and_then(|names| names.iter().map(only).collect::<Option<Vec<u32>>>());
    let Some(found) = found else {
        return table.area;
    };
    Rect {
        left: found.iter().copied().min().unwrap_or(table.area.left),
        right: found.iter().copied().max().unwrap_or(table.area.right),
        ..table.area
    }
}
