//! Which cells a formula needs and in what order to work them out, and the
//! walk over its tree.

use super::parse::{Node, Op, parse};
use super::rules::{NUMERAL, WORD};
use super::value::{Area, Fault, Grid as Many, Known, Operand, Unknown, Value};
use super::{Scope, dates, lookup, math, ops, stats, text};
use crate::{
    Refusal,
    sheet::{
        CellContent,
        address::{MAX_COL, MAX_ROW, Rect},
        book::{Book, Table},
        filled,
        formula::{self, Item},
        graph::Point,
        grid::{Cell, Grid, Kind},
        structured,
    },
};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    rc::Rc,
};

/// A formula ends early with the error its result is, or with not being known.
#[derive(Debug)]
pub(crate) enum Stop {
    Fault(Fault),
    Unknown(Unknown),
}

impl From<Fault> for Stop {
    fn from(fault: Fault) -> Self {
        Self::Fault(fault)
    }
}

impl From<Unknown> for Stop {
    fn from(unknown: Unknown) -> Self {
        Self::Unknown(unknown)
    }
}

pub(crate) type Out<T> = Result<T, Stop>;

pub(crate) fn unknown<T>(why: &'static str) -> Out<T> {
    Err(Stop::Unknown(Unknown(why)))
}

const CIRCLE: Unknown = Unknown("the formulas refer to each other in a circle");
const MUCH: Unknown = Unknown("it takes too much work");
const ARRAY: Unknown = Unknown("it is an array formula");
const UNREAD: Unknown = Unknown("the formula uses something that isn't worked out here");
const RANGE: &str = "a range stands where one value is needed";
/// Cells an array in a formula may have.
const MOST_MANY: usize = 1_000_000;
/// Names in terms of names, and arguments inside arguments: Excel's own bound.
const DEEPEST: usize = 64;

pub(crate) struct Engine<'a> {
    book: &'a Book,
    tables: &'a [Table],
    grids: &'a [Option<&'a Grid>],
    /// For each sheet, the cells an array or data table fills.
    fills: Vec<BTreeMap<usize, usize>>,
    scope: Scope,
    /// Dates count from 1904.
    pub old_dates: bool,
    steps: usize,
    sheets: HashMap<String, usize>,
    values: HashMap<Point, Known<Value>>,
    /// Cells begun: one met again before it has a value is in a circle.
    open: HashSet<Point>,
    names: HashMap<usize, Option<Rc<Node>>>,
    /// The rules met in the cell being worked out, and in each one done.
    met: BTreeSet<&'static str>,
    differs: HashMap<Point, BTreeSet<&'static str>>,
    depth: usize,
    /// The cell being worked out.
    pub home: Point,
}

impl<'a> Engine<'a> {
    pub fn new(
        book: &'a Book,
        tables: &'a [Table],
        grids: &'a [Option<&'a Grid>],
        scope: Scope,
        (old_dates, steps): (bool, usize),
    ) -> Result<Self, Refusal> {
        let fills = grids
            .iter()
            .map(|g| g.map_or_else(|| Ok(BTreeMap::new()), filled));
        let sheets = book.sheets.iter().enumerate();
        Ok(Self {
            book,
            tables,
            grids,
            fills: fills.collect::<Result<_, _>>()?,
            scope,
            old_dates,
            steps,
            sheets: sheets.map(|(i, s)| (s.name.to_lowercase(), i)).collect(),
            values: HashMap::new(),
            open: HashSet::new(),
            names: HashMap::new(),
            met: BTreeSet::new(),
            differs: HashMap::new(),
            depth: 0,
            home: (0, 1, 1),
        })
    }

    /// Notes a rule that not every program follows: see `rules`.
    pub fn note(&mut self, rule: &'static str) {
        self.met.insert(rule);
    }

    /// The rules a cell's value rests on, those of the cells it reads included.
    pub fn differs(&self, at: Point) -> Vec<&'static str> {
        let met = self.differs.get(&at);
        met.into_iter().flatten().copied().collect()
    }

    /// A value where a number is expected.
    fn number(&mut self, value: &Value) -> Out<f64> {
        let number = value.number()??;
        if matches!(value, Value::Text(text) if text.contains('.')) {
            self.note(NUMERAL);
        }
        Ok(number)
    }

    /// A value where text is expected.
    pub fn text(&mut self, value: &Value) -> Out<String> {
        if matches!(value, Value::Bool(_)) {
            self.note(WORD);
        }
        Ok(value.text()??)
    }

    fn binary(&mut self, op: Op, a: &Value, b: &Value) -> Out<Value> {
        for value in [a, b] {
            match op {
                Op::Join => drop(self.text(value)?),
                Op::Add | Op::Subtract | Op::Multiply | Op::Divide | Op::Power => {
                    self.number(value)?;
                }
                _ => {}
            }
        }
        ops::binary(op, a, b)
    }

    pub fn spend(&mut self, steps: usize) -> Known<()> {
        self.steps = self.steps.checked_sub(steps).ok_or(MUCH)?;
        Ok(())
    }

    fn at(&self, (sheet, row, col): Point) -> Option<(usize, &'a Cell)> {
        let grid = self.grids.get(sheet).copied().flatten()?;
        let index = grid.find(row, col)?;
        Some((index, &grid.cells[index]))
    }

    /// The value of a cell, with everything it needs worked out before it.
    pub fn settle(&mut self, target: Point) -> Known<Value> {
        let mut waiting = vec![(target, false)];
        while let Some((at, ready)) = waiting.pop() {
            if self.values.contains_key(&at) {
                continue;
            }
            if ready {
                self.met.clear();
                let value = self.work(at);
                let told = value.is_ok();
                self.values.insert(at, value);
                if told && !self.met.is_empty() {
                    self.differs.insert(at, std::mem::take(&mut self.met));
                }
                continue;
            }
            if !self.open.insert(at) {
                continue;
            }
            waiting.push((at, true));
            match self.needs(at) {
                Ok(needs) => {
                    let new = needs.into_iter();
                    let new =
                        new.filter(|n| !self.values.contains_key(n) && !self.open.contains(n));
                    waiting.extend(new.map(|n| (n, false)));
                }
                Err(why) => {
                    self.values.insert(at, Err(why));
                }
            }
        }
        self.values.get(&target).cloned().unwrap_or(Err(CIRCLE))
    }

    fn formula(&self, at: Point) -> Known<Node> {
        let (_, cell) = self.at(at).ok_or(UNREAD)?;
        let formula = cell.formula.as_ref().ok_or(UNREAD)?;
        if formula.spills || matches!(formula.kind, Kind::Array(_) | Kind::Table(_)) {
            return Err(ARRAY);
        }
        formula.text.as_deref().and_then(parse).ok_or(UNREAD)
    }

    fn work(&mut self, at: Point) -> Known<Value> {
        let node = self.formula(at)?;
        self.home = at;
        self.depth = 0;
        let found = match self.operand(&node)? {
            // A cell shows the first of an array written out in its formula.
            Operand::Grid(grid) => {
                let first = grid.cells.into_iter().next();
                Operand::One(first.unwrap_or(Value::Blank))
            }
            other => other,
        };
        let value = match self.one(found) {
            Ok(value) => value,
            Err(Stop::Fault(fault)) => Value::Fault(fault),
            Err(Stop::Unknown(why)) => return Err(why),
        };
        Ok(match value {
            Value::Text(text) if text.encode_utf16().count() > 32_767 => Value::Fault(Fault::Value),
            other => other,
        })
    }

    /// The formula cells without a value that a cell's formula names, whichever
    /// of them it then turns out to read.
    fn needs(&mut self, at: Point) -> Known<Vec<Point>> {
        let node = self.formula(at)?;
        self.home = at;
        let mut found = Vec::new();
        self.named(&node, &mut found, 0)?;
        Ok(found)
    }

    fn named(&mut self, node: &Node, found: &mut Vec<Point>, depth: usize) -> Known<()> {
        if depth > DEEPEST {
            return Err(MUCH);
        }
        match node {
            Node::Negate(inner) | Node::Percent(inner) => self.named(inner, found, depth + 1),
            Node::Binary(..) => {
                let (first, rest) = spine(node);
                let mut each = std::iter::once(first).chain(rest.into_iter().map(|r| r.1));
                each.try_for_each(|n| self.named(n, found, depth + 1))
            }
            Node::Call(_, arguments) => {
                let mut each = arguments.iter().flatten();
                each.try_for_each(|a| self.named(a, found, depth + 1))
            }
            Node::Reference(item) => {
                if let Item::Name { sheet, name } = item
                    && let Some(index) = self.defined(sheet.as_deref(), name)
                {
                    return match self.name(index) {
                        Some(inner) => self.named(&inner, found, depth + 1),
                        None => Ok(()),
                    };
                }
                // What can't be told is said when it is read, if it is.
                let Ok(area) = self.area(item) else {
                    return Ok(());
                };
                let grid = self.grids.get(area.sheet).copied().flatten();
                let Some(grid) = grid else { return Ok(()) };
                for index in self.inside(area)? {
                    let cell = &grid.cells[index];
                    if cell.formula.is_some() && !self.stored(cell) {
                        found.push((area.sheet, cell.row, cell.col));
                    }
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn stored(&self, cell: &Cell) -> bool {
        self.scope == Scope::Missing && cell.value.is_some()
    }

    /// The listed cells of an area, in row and column order.
    fn inside(&mut self, area: Area) -> Known<Vec<usize>> {
        let Some(grid) = self.grids.get(area.sheet).copied().flatten() else {
            return Ok(Vec::new());
        };
        let rect = area.rect;
        let cells = &grid.cells;
        let from = cells.partition_point(|c| (c.row, c.col) < (rect.top, rect.left));
        let to = cells.partition_point(|c| (c.row, c.col) <= (rect.bottom, rect.right));
        self.spend(1 + to.saturating_sub(from))?;
        let all = from..to.max(from);
        Ok(all
            .filter(|&i| rect.holds(cells[i].row, cells[i].col))
            .collect())
    }

    fn defined(&self, sheet: Option<&str>, name: &str) -> Option<usize> {
        let scope = match sheet {
            Some(sheet) => Some(*self.sheets.get(&sheet.to_lowercase())?),
            None => Some(self.home.0),
        };
        let named = |scope: Option<usize>| {
            let mut names = self.book.names.iter();
            names.position(|n| n.sheet == scope && n.name.eq_ignore_ascii_case(name))
        };
        named(scope).or_else(|| named(None))
    }

    /// A defined name's own formula. Relative references would move with the
    /// cell that uses the name.
    fn name(&mut self, index: usize) -> Option<Rc<Node>> {
        if let Some(known) = self.names.get(&index) {
            return known.clone();
        }
        let text = &self.book.names[index].formula;
        let fixed = formula::tokens(text).and_then(|t| formula::scan(&t));
        let fixed = fixed.is_some_and(|items| {
            items.iter().all(|item| match item {
                Item::Area(area) => !area.from.relative() && !area.to.relative(),
                _ => true,
            })
        });
        let found = parse(text).filter(|_| fixed).map(Rc::new);
        self.names.insert(index, found.clone());
        found
    }

    /// The cells a reference names, which must be on one sheet.
    fn area(&self, item: &Item) -> Out<Area> {
        match item {
            Item::Area(area) => {
                let sheet = match &area.sheets {
                    None => self.home.0,
                    Some((name, None)) => {
                        let known = self.sheets.get(&name.to_lowercase());
                        *known.ok_or(Fault::Ref)?
                    }
                    Some(_) => return unknown("it reads a span of sheets"),
                };
                let rect = area.rect();
                Ok(Area { sheet, rect })
            }
            Item::Table { table, spec } => self.table(table.as_deref(), spec),
            Item::Name { name, .. } => match self.table_named(name) {
                Some(table) => body(table),
                None => Err(Fault::Name.into()),
            },
            Item::Call { .. } => Err(UNREAD.into()),
        }
    }

    fn table_named(&self, name: &str) -> Option<&'a Table> {
        let mut tables = self.tables.iter();
        tables.find(|t| t.name.eq_ignore_ascii_case(name))
    }

    /// `Table[Column]` and `Table[@Column]`; other forms aren't worked out.
    fn table(&self, name: Option<&str>, spec: &str) -> Out<Area> {
        let (sheet, row, col) = self.home;
        let holds = |t: &&Table| t.sheet == sheet && t.area.holds(row, col);
        let table = match name {
            Some(name) => self.table_named(name),
            None => self.tables.iter().find(holds),
        };
        let table = table.ok_or(Fault::Ref)?;
        let inside = spec.trim_start_matches('[');
        let here = inside.starts_with('@');
        if spec.contains('#') || spec.matches('[').count() > 1 {
            return unknown("it uses a table reference that isn't worked out here");
        }
        let columns = structured::columns(spec).ok_or(UNREAD)?;
        let [column] = columns.as_slice() else {
            return unknown("it uses a table reference that isn't worked out here");
        };
        let same = |c: &&String| c.trim().eq_ignore_ascii_case(column.trim());
        let mut places = (0u32..).zip(&table.columns).filter(|(_, c)| same(c));
        let (place, _) = places.next().ok_or(Fault::Ref)?;
        if places.next().is_some() {
            return Err(UNREAD.into());
        }
        let whole = body(table)?;
        let at = table.area.left + place;
        let (top, bottom) = if here {
            if sheet != table.sheet || !(whole.rect.top..=whole.rect.bottom).contains(&row) {
                return Err(Fault::Value.into());
            }
            (row, row)
        } else {
            (whole.rect.top, whole.rect.bottom)
        };
        let rect = Rect {
            top,
            left: at,
            bottom,
            right: at,
        };
        Ok(Area {
            sheet: table.sheet,
            rect,
        })
    }

    /// One cell's value.
    pub fn cell(&mut self, at: Point) -> Out<Value> {
        self.spend(1)?;
        let Some((index, cell)) = self.at(at) else {
            return Ok(Value::Blank);
        };
        let shown = || match &cell.value {
            None => Ok(Value::Blank),
            Some(CellContent::Number(number)) => Ok(Value::Number(*number)),
            Some(CellContent::Text(text)) => Ok(Value::Text(text.clone())),
            Some(CellContent::Bool(on)) => Ok(Value::Bool(*on)),
            Some(CellContent::Error(name)) => match Fault::parse(name) {
                Some(fault) => Ok(Value::Fault(fault)),
                None => unknown("it reads an error that isn't known here"),
            },
            Some(_) => Err(UNREAD.into()),
        };
        if cell.formula.is_none() {
            // Part of an array whose results were dropped.
            let gone = cell.value.is_none() && self.fills[at.0].contains_key(&index);
            return if gone { Err(ARRAY.into()) } else { shown() };
        }
        if self.stored(cell) {
            return shown();
        }
        if let Some(met) = self.differs.get(&at) {
            self.met.extend(met);
        }
        match self.values.get(&at) {
            Some(Ok(Value::Blank)) => Ok(Value::Number(0.0)),
            Some(Ok(value)) => Ok(value.clone()),
            // Better what the file says than nothing.
            Some(Err(_)) if cell.value.is_some() => shown(),
            Some(Err(why)) => Err((*why).into()),
            None => Err(CIRCLE.into()),
        }
    }

    /// The values an area lists, with blanks left out.
    pub fn listed(&mut self, area: Area) -> Out<Vec<Value>> {
        let found = self.placed(area)?;
        Ok(found.into_iter().map(|(_, value)| value).collect())
    }

    /// The same with where each stands in the area.
    pub fn placed(&mut self, area: Area) -> Out<Vec<((u32, u32), Value)>> {
        let mut found = Vec::new();
        for index in self.inside(area)? {
            let Some(grid) = self.grids[area.sheet] else {
                continue;
            };
            let (row, col) = (grid.cells[index].row, grid.cells[index].col);
            match self.cell((area.sheet, row, col))? {
                Value::Blank => {}
                value => {
                    let at = (row - area.rect.top, col - area.rect.left);
                    found.push((at, value));
                }
            }
        }
        Ok(found)
    }

    /// Every cell of an operand, blanks among them.
    pub fn many(&mut self, operand: Operand) -> Out<Many> {
        let area = match operand {
            Operand::Grid(grid) => return Ok(grid),
            Operand::One(value) => {
                return Ok(Many {
                    columns: 1,
                    cells: vec![value],
                });
            }
            Operand::Area(area) => area,
        };
        let size = area.rows() as usize * area.columns() as usize;
        if size > MOST_MANY {
            return Err(MUCH.into());
        }
        self.spend(size)?;
        let columns = area.columns() as usize;
        let mut cells = vec![Value::Blank; size];
        for ((row, col), value) in self.placed(area)? {
            cells[row as usize * columns + col as usize] = value;
        }
        Ok(Many { columns, cells })
    }

    /// The one value an operand is. A range where one is needed means different
    /// things to different programs.
    pub fn one(&mut self, operand: Operand) -> Out<Value> {
        match operand {
            Operand::One(value) => Ok(value),
            Operand::Area(area) if area.rows() == 1 && area.columns() == 1 => {
                self.cell((area.sheet, area.rect.top, area.rect.left))
            }
            Operand::Grid(grid) if grid.cells.len() == 1 => {
                let only = grid.cells.into_iter().next();
                Ok(only.unwrap_or(Value::Blank))
            }
            _ => unknown(RANGE),
        }
    }

    pub fn scalar(&mut self, node: &Node) -> Out<Value> {
        let found = self.operand(node)?;
        self.one(found)
    }

    pub fn operand(&mut self, node: &Node) -> Known<Operand> {
        self.within(node, false)
    }

    /// An operand where arrays are worked out cell by cell, as SUMPRODUCT does.
    pub fn arrayed(&mut self, node: &Node) -> Known<Operand> {
        self.within(node, true)
    }

    fn within(&mut self, node: &Node, many: bool) -> Known<Operand> {
        self.spend(1)?;
        self.depth += 1;
        if self.depth > DEEPEST {
            return Err(MUCH);
        }
        let found = self.walk(node, many);
        self.depth -= 1;
        match found {
            Ok(operand) => Ok(operand),
            Err(Stop::Fault(fault)) => Ok(Operand::One(Value::Fault(fault))),
            Err(Stop::Unknown(why)) => Err(why),
        }
    }

    fn walk(&mut self, node: &Node, many: bool) -> Out<Operand> {
        match node {
            Node::Number(number) => Ok(Operand::One(Value::Number(*number))),
            Node::Text(text) => Ok(Operand::One(Value::Text(text.clone()))),
            Node::Bool(on) => Ok(Operand::One(Value::Bool(*on))),
            Node::Error(name) => Err(Fault::parse(name).map_or(UNREAD.into(), Stop::Fault)),
            Node::Reference(item) => self.referred(item, many),
            Node::Negate(inner) => {
                let minus = Operand::One(Value::Number(-1.0));
                let inner = self.within(inner, many)?;
                self.combined(Op::Multiply, inner, minus, many)
            }
            Node::Percent(inner) => {
                let hundred = Operand::One(Value::Number(100.0));
                let inner = self.within(inner, many)?;
                self.combined(Op::Divide, inner, hundred, many)
            }
            Node::Binary(..) => self.chained(node, many),
            Node::Rows(rows) => {
                let columns = rows.first().map_or(0, Vec::len);
                let mut cells = Vec::new();
                for element in rows.iter().flatten() {
                    let found = self.within(element, false)?;
                    cells.push(self.one(found)?);
                }
                Ok(Operand::Grid(Many { columns, cells }))
            }
            Node::Call(name, arguments) => self.call(name, arguments),
        }
    }

    fn referred(&mut self, item: &Item, many: bool) -> Out<Operand> {
        if let Item::Name { sheet, name } = item
            && let Some(index) = self.defined(sheet.as_deref(), name)
        {
            let Some(inner) = self.name(index) else {
                return unknown("it uses a name that isn't worked out here");
            };
            return Ok(self.within(&inner, many)?);
        }
        let area = self.area(item)?;
        if area.rect.bottom > MAX_ROW || area.rect.right > MAX_COL {
            return Err(Fault::Ref.into());
        }
        Ok(Operand::Area(area))
    }

    /// Operators from left to right. A sum of a thousand terms nests a thousand
    /// deep to the left, so it is walked along rather than into.
    fn chained(&mut self, node: &Node, many: bool) -> Out<Operand> {
        let (first, rest) = spine(node);
        let mut found = self.within(first, many)?;
        for (op, right) in rest {
            let right = self.within(right, many)?;
            found = self.combined(op, found, right, many)?;
        }
        Ok(found)
    }

    fn combined(&mut self, op: Op, a: Operand, b: Operand, many: bool) -> Out<Operand> {
        let single = |o: &Operand| match o {
            Operand::One(_) => true,
            Operand::Area(area) => area.rows() == 1 && area.columns() == 1,
            Operand::Grid(grid) => grid.cells.len() == 1,
        };
        if single(&a) && single(&b) || !many {
            let (a, b) = (self.one(a)?, self.one(b)?);
            return self.binary(op, &a, &b).map(Operand::One);
        }
        let (a, b) = (self.many(a)?, self.many(b)?);
        let same = a.columns == b.columns && a.cells.len() == b.cells.len();
        if !same && a.cells.len() != 1 && b.cells.len() != 1 {
            return unknown("it combines ranges of different sizes");
        }
        let (columns, size) = (a.columns.max(b.columns), a.cells.len().max(b.cells.len()));
        self.spend(size)?;
        let pick = |grid: &Many, at: usize| grid.cells[at.min(grid.cells.len() - 1)].clone();
        let mut cells = Vec::with_capacity(size);
        for at in 0..size {
            // An error is one cell's own; what isn't known spoils them all.
            cells.push(match self.binary(op, &pick(&a, at), &pick(&b, at)) {
                Ok(value) => value,
                Err(Stop::Fault(fault)) => Value::Fault(fault),
                Err(why) => return Err(why),
            });
        }
        Ok(Operand::Grid(Many { columns, cells }))
    }

    fn call(&mut self, name: &str, arguments: &[Option<Node>]) -> Out<Operand> {
        let name = name.strip_prefix("_XLFN.").unwrap_or(name);
        let given = Given(arguments);
        let groups = [
            ops::logic,
            math::call,
            stats::call,
            lookup::call,
            text::call,
            dates::call,
        ];
        for group in groups {
            if let Some(found) = group(self, name, given)? {
                return Ok(found);
            }
        }
        unknown("it uses a function that isn't worked out here")
    }
}

/// The leftmost operand of a chain of operators, and each operator with what
/// stands to its right.
fn spine(node: &Node) -> (&Node, Vec<(Op, &Node)>) {
    let (mut at, mut rest) = (node, Vec::new());
    while let Node::Binary(op, left, right) = at {
        rest.push((*op, &**right));
        at = left;
    }
    rest.reverse();
    (at, rest)
}

/// A table's rows between its headers and its totals.
fn body(table: &Table) -> Out<Area> {
    let rect = Rect {
        top: table.area.top + table.headers,
        bottom: table.area.bottom.saturating_sub(table.totals),
        ..table.area
    };
    if rect.top > rect.bottom {
        return Err(UNREAD.into());
    }
    Ok(Area {
        sheet: table.sheet,
        rect,
    })
}

/// A call's arguments, some of which may be left out.
#[derive(Clone, Copy)]
pub(crate) struct Given<'n>(pub &'n [Option<Node>]);

impl<'n> Given<'n> {
    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn node(&self, at: usize) -> Option<&'n Node> {
        self.0.get(at).and_then(Option::as_ref)
    }

    pub fn operand(&self, engine: &mut Engine, at: usize) -> Out<Operand> {
        match self.node(at) {
            Some(node) => Ok(engine.operand(node)?),
            None => Ok(Operand::One(Value::Blank)),
        }
    }

    pub fn value(&self, engine: &mut Engine, at: usize) -> Out<Value> {
        match self.node(at) {
            Some(node) => engine.scalar(node),
            None => Ok(Value::Blank),
        }
    }

    pub fn number(&self, engine: &mut Engine, at: usize) -> Out<f64> {
        let value = self.value(engine, at)?;
        engine.number(&value)
    }

    /// The number, or this where the argument isn't given at all.
    pub fn number_or(&self, engine: &mut Engine, at: usize, default: f64) -> Out<f64> {
        if at < self.len() {
            self.number(engine, at)
        } else {
            Ok(default)
        }
    }

    pub fn text(&self, engine: &mut Engine, at: usize) -> Out<String> {
        let value = self.value(engine, at)?;
        engine.text(&value)
    }

    pub fn truth(&self, engine: &mut Engine, at: usize) -> Out<bool> {
        Ok(self.value(engine, at)?.truth()?)
    }

    pub fn area(&self, engine: &mut Engine, at: usize) -> Out<Area> {
        match self.operand(engine, at)? {
            Operand::Area(area) => Ok(area),
            Operand::One(Value::Fault(fault)) => Err(fault.into()),
            _ => unknown("it gives a value where a range belongs"),
        }
    }
}
