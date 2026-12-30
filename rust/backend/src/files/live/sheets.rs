//! Google Sheets: reading a window of one, and an edit with a look before and after it.
//!
//! Google has no revisions here. Whoever writes last wins, and nobody is told. So the
//! server compares what the person saw with what is there right before it writes, and what
//! it wrote with what is there right after. Between those moments something can still be
//! overwritten without a word.
use super::{
    KEPT, KEPT_MS, READ_MS, Trip, WRITE_MS, call,
    cells::{Needs, Plan, Tab, Tabs, Written},
    expired,
    grid::{self, Area, Book, Lines, Window},
    journal::Known,
    on_its_way,
    plan::STEPS,
    refused, throttle, unknown, unreached,
};
use crate::{
    Caller, Error, Result, State,
    files::{
        edit::Refusal,
        engines::in_place,
        native::{Entry, look},
    },
};
use aulora_api::{
    Id,
    documents::{CellContent, Content, Edits, SheetEdit},
    files::{
        EditedGoogle, GoogleChange, GoogleContent, GoogleTab, Place, ReadGoogle, Review,
        ReviewedCell,
    },
};
use aulora_drive_sync::DriveError;
use aulora_google_drive::undone;
use serde_json::json;
use std::{collections::BTreeSet, sync::Arc};

/// The largest window that is read at once.
const CELLS: u64 = 50_000;
/// What is shown if nobody says what they want to see.
const FIRST: (u32, u32) = (200, 26);
/// After this long a request that nobody heard of again isn't expected to arrive any more.
const LATE_MS: i64 = 2 * WRITE_MS;
/// How long the numbers of edits stay in the document.
const STALE_MS: i64 = 10 * 60 * 1000;
/// At the end of a revision: somebody else has changed the spreadsheet before the edit that made it,
/// maybe where the person hasn't looked. Whoever goes on from there without a new look can set plain
/// values, which are compared, and nothing that needs the [very version](Needs::exact).
const UNSEEN: char = '+';

const SHIFTED: &str = "somebody added or removed rows or columns there";
const CHANGED: &str = "somebody changed what one of the cells holds";
const LOST: &str = "somebody changed what would be removed";
const LINE: &str = "somebody changed that row or column";
const LOOK: &str = "somebody changed the look of that too";
const SIZE: &str = "somebody changed that size too";
const NUMBER: &str =
    "that cell shows numbers in another way now, so this one would mean something else";

/// A window that is kept in memory as somebody saw it.
pub(in crate::files) struct Kept {
    google: Id,
    revision: String,
    at: i64,
    tabs: Arc<Tabs>,
    window: Arc<Window>,
}

/// All that they saw of this revision, latest first, and what the sheets were called.
fn remembered(state: &State, google: &Id, revision: &str) -> (Option<Arc<Tabs>>, Vec<Arc<Window>>) {
    let mut kept = crate::files::hold(&state.files().windows);
    let now = state.now();
    kept.retain(|one| one.at > now - KEPT_MS);
    let found = kept.iter().rev();
    let found = found.filter(|one| one.google == *google && one.revision == revision);
    let found: Vec<&Kept> = found.collect();
    (
        found.first().map(|one| one.tabs.clone()),
        found.iter().map(|one| one.window.clone()).collect(),
    )
}

fn names(book: &Book) -> Arc<Tabs> {
    let each = book.sheets.iter().map(|info| {
        let tab = Tab {
            name: info.title.clone(),
            size: (info.rows, info.columns),
        };
        (info.id, tab)
    });
    Arc::new(each.collect())
}

fn remember(state: &State, google: &Id, revision: &str, tabs: &Arc<Tabs>, window: Arc<Window>) {
    let mut kept = crate::files::hold(&state.files().windows);
    let same = |one: &Kept| {
        let place = (one.window.sheet, one.window.area) == (window.sheet, window.area);
        one.google == *google && one.revision == revision && place
    };
    kept.retain(|one| !same(one));
    kept.push_back(Kept {
        google: google.clone(),
        revision: revision.to_owned(),
        at: state.now(),
        tabs: tabs.clone(),
        window,
    });
    while kept.len() > 1 && kept.iter().map(|one| one.window.weight()).sum::<usize>() > KEPT {
        kept.pop_front();
    }
}

async fn structure(state: &State, connection: &str, drive_file: &str) -> Result<Book> {
    let adapter = crate::files::drive::google(state).await?;
    let call = call(connection, READ_MS);
    let bytes = adapter.spreadsheet(&call, drive_file, &[], grid::STRUCTURE);
    grid::read_book(&bytes.await.map_err(unreached)?).map_err(refused)
}

/// Reads these areas at one moment.
async fn windows(
    state: &State,
    connection: &str,
    drive_file: &str,
    book: &Book,
    areas: &[(i64, Area)],
) -> Result<Vec<Window>> {
    if areas.is_empty() {
        return Ok(Vec::new());
    }
    let ranges = areas.iter().filter_map(|(sheet, area)| {
        let info = book.sheets.iter().find(|info| info.id == *sheet)?;
        Some(grid::within(&info.title, area))
    });
    let ranges: Vec<String> = ranges.collect();
    let adapter = crate::files::drive::google(state).await?;
    let call = call(connection, READ_MS);
    let bytes = adapter.spreadsheet(&call, drive_file, &ranges, grid::WINDOW);
    let (bytes, areas) = (bytes.await.map_err(unreached)?, areas.to_vec());
    let read = tokio::task::spawn_blocking(move || grid::read_windows(&bytes, &areas));
    read.await.map_err(anyhow::Error::from)?.map_err(refused)
}

pub(super) async fn read(
    state: &State,
    caller: &Caller,
    entry: &Entry,
    asked: &ReadGoogle,
) -> Result<GoogleContent> {
    throttle(state, caller, "read").await?;
    if asked.part > 0 {
        return Err(Error::invalid("There is no such part."));
    }
    let connection = entry.connection()?;
    // Its time first: what changes while this reads then counts as newer.
    let (native, modified) = look(state, connection, &entry.drive_file).await?;
    let book = structure(state, connection, &entry.drive_file).await?;
    let info = match &asked.tab {
        Some(name) => book.sheets.iter().find(|info| info.title == *name),
        None => {
            let mut shown = book.sheets.iter().filter(|info| info.grid && !info.hidden);
            shown.next()
        }
    };
    let info = info.ok_or_else(|| Error::invalid("There is no such sheet any more."))?;
    if !info.grid || info.rows == 0 || info.columns == 0 {
        return Err(Error::invalid("That sheet has no cells."));
    }
    let area = match &asked.range {
        Some(range) => grid::area(range).map_err(refused)?,
        None => Area {
            top: 0,
            left: 0,
            bottom: FIRST.0,
            right: FIRST.1,
        },
    };
    let area = Area {
        bottom: area.bottom.min(info.rows),
        right: area.right.min(info.columns),
        ..area
    };
    if area.cells() == 0 {
        return Err(Error::invalid("The sheet ends before that range."));
    }
    if area.cells() > CELLS {
        return Err(Error::invalid("At most 50,000 cells can be read at once."));
    }
    let wanted = [(info.id, area)];
    let mut found = windows(state, connection, &entry.drive_file, &book, &wanted).await?;
    let window = Arc::new(found.swap_remove(0));
    let revision = modified.to_string();
    let known = names(&book);
    remember(state, &entry.id, &revision, &known, window.clone());
    let tabs = book.sheets.iter().map(|info| GoogleTab {
        id: info.title.clone(),
        title: info.title.clone(),
        level: 0,
        size: info.grid.then_some((info.rows, info.columns)),
    });
    Ok(GoogleContent {
        revision,
        can_edit: native.can_edit,
        tabs: tabs.collect(),
        tab: info.title.clone(),
        parts: 1,
        content: Content::Workbook(grid::workbook(&book, &window)),
    })
}

fn steps(change: &GoogleChange) -> Result<&[SheetEdit], Refusal> {
    let GoogleChange::Edit {
        edits: Edits::Workbook(steps),
        ..
    } = change
    else {
        return Err(Refusal::No("those aren't changes of a spreadsheet".into()));
    };
    match steps.len() {
        0 => Err(Refusal::No("nothing was asked for".into())),
        1..=STEPS => Ok(steps),
        _ => Err(Refusal::No("those are too many changes at once".into())),
    }
}

/// The areas to read again before anything is written: what the person saw of the sheets
/// that are named, and what they didn't see of it.
fn wanted(needs: &Needs, seen: &[Arc<Window>]) -> Vec<(i64, Area)> {
    let named: BTreeSet<i64> = needs
        .rows
        .iter()
        .chain(&needs.columns)
        .map(|(sheet, _)| *sheet)
        .chain(needs.gone_sheets.iter().copied())
        .collect();
    let old = seen.iter().filter(|window| named.contains(&window.sheet));
    let mut areas: Vec<(i64, Area)> = old.map(|window| (window.sheet, window.area)).collect();
    for (sheet, row, column, _) in &needs.seen {
        let known = |(id, area): &(i64, Area)| id == sheet && area.holds(*row, *column);
        if !areas.iter().any(known) {
            areas.push((*sheet, one(*row, *column)));
        }
    }
    areas.extend(needs.merged.iter().map(|(sheet, area, _)| (*sheet, *area)));
    areas
}

fn one(row: u32, column: u32) -> Area {
    Area {
        top: row,
        left: column,
        bottom: row + 1,
        right: column + 1,
    }
}

/// Whether the sheet still has all of this area.
fn fits(book: &Book, (sheet, area): &(i64, Area)) -> bool {
    let mut sheets = book.sheets.iter().filter(|info| info.id == *sheet);
    sheets.any(|info| area.bottom <= info.rows && area.right <= info.columns)
}

fn content(windows: &[Window], sheet: i64, row: u32, column: u32) -> Option<CellContent> {
    let mut found = windows.iter();
    let found = found.find(|window| window.sheet == sheet && window.area.holds(row, column));
    found.map(|window| window.content(row, column))
}

/// A window that they saw of a sheet, and the same part of it now. A window can have 50,000 cells and
/// an edit 100 steps, so what the lines hold is worked out once.
struct Pair<'a> {
    old: &'a Window,
    new: &'a Window,
    /// What the rows hold, then and now, and what the columns hold.
    rows: (Lines, Lines),
    columns: (Lines, Lines),
}

impl Pair<'_> {
    fn lines(&self, columns: bool) -> (&Lines, &Lines) {
        let (was, is) = if columns { &self.columns } else { &self.rows };
        (was, is)
    }
}

fn pairs<'a>(seen: &'a [Arc<Window>], now: &'a [Window]) -> Vec<Pair<'a>> {
    let each = seen.iter().filter_map(|old| {
        let same = |new: &&Window| new.sheet == old.sheet && new.area == old.area;
        let (old, new) = (old.as_ref(), now.iter().find(same)?);
        Some(Pair {
            old,
            new,
            rows: (old.lines(false), new.lines(false)),
            columns: (old.lines(true), new.lines(true)),
        })
    });
    each.collect()
}

fn of<'a>(pairs: &'a [Pair<'a>], sheet: i64) -> impl Iterator<Item = &'a Pair<'a>> {
    pairs.iter().filter(move |pair| pair.old.sheet == sheet)
}

/// Whether these stretches cover everything up to `end`.
fn covers(mut stretches: Vec<(u32, u32)>, end: u32) -> bool {
    stretches.sort_unstable();
    let far = stretches.into_iter().fold(
        0,
        |far, (from, to)| {
            if from <= far { far.max(to) } else { far }
        },
    );
    far >= end
}

/// Whatever goes has to be what the person saw, all of it. False if they didn't see all of
/// it, or if there is more to it than a window shows.
fn stays(book: &Book, needs: &Needs, pairs: &[Pair<'_>]) -> Result<bool, Refusal> {
    let lost = || Err(Refusal::Moved(LOST.into()));
    let mut certain = true;
    for (lines, columns) in [(&needs.gone_rows, false), (&needs.gone_columns, true)] {
        for (sheet, line) in lines {
            let mut across = Vec::new();
            for Pair { old, new, .. } in of(pairs, *sheet) {
                let area = old.area;
                let (own, side) = match columns {
                    true => (area.left..area.right, (area.top, area.bottom)),
                    false => (area.top..area.bottom, (area.left, area.right)),
                };
                if !own.contains(line) {
                    continue;
                }
                if !old.agrees(new, columns, *line) {
                    return lost();
                }
                across.push(side);
            }
            let info = book.sheets.iter().find(|info| info.id == *sheet);
            let end = info.map(|info| if columns { info.rows } else { info.columns });
            certain &= end.is_some_and(|end| covers(across, end));
        }
    }
    for sheet in &needs.gone_sheets {
        for Pair { old, new, .. } in of(pairs, *sheet) {
            let mut rows = old.area.top..old.area.bottom;
            if !rows.all(|row| old.agrees(new, false, row)) {
                return lost();
            }
        }
        // Charts, filters and rules go with it, and no window shows them.
        certain = false;
    }
    Ok(certain)
}

/// Whether rows and columns are where they were on the sheets that the edit names. A window shows
/// only a part of a sheet, and the last row of it can be another one because one came in front.
/// So the sheet also has to have as many rows and columns as before.
fn stand(book: &Book, known: &Tabs, needs: &Needs, pairs: &[Pair<'_>]) -> Result<(), Refusal> {
    let moved = || Err(Refusal::Moved(SHIFTED.into()));
    let named = needs.rows.iter().chain(&needs.columns);
    let named: BTreeSet<i64> = named.map(|(sheet, _)| *sheet).collect();
    for sheet in named {
        let info = book.sheets.iter().find(|info| info.id == sheet);
        let size = info.map(|info| (info.rows, info.columns));
        if size != known.get(&sheet).map(|tab| tab.size) {
            return moved();
        }
        for pair in of(pairs, sheet) {
            let is_kept = |columns| {
                let (was, is) = pair.lines(columns);
                in_place(was, is)
            };
            if !is_kept(false) || !is_kept(true) {
                return moved();
            }
        }
    }
    Ok(())
}

/// Whether what an edit replaces looks and counts as it did. False if no window that the person
/// saw shows it.
fn looks_same(needs: &Needs, pairs: &[Pair<'_>], now: &[Window]) -> Result<bool, Refusal> {
    let moved = |why: &'static str| Err(Refusal::Moved(why.into()));
    let mut certain = true;
    for (sheet, columns, (from, to)) in &needs.kept {
        let mut shown = false;
        for pair in of(pairs, *sheet) {
            let area = pair.old.area;
            let (first, last) = match columns {
                true => (area.left, area.right),
                false => (area.top, area.bottom),
            };
            shown |= first <= *from && *to <= last;
            let (was, is) = pair.lines(*columns);
            if !was.range(*from..*to).eq(is.range(*from..*to)) {
                return moved(LINE);
            }
        }
        certain &= shown;
    }
    for (sheet, column) in &needs.heads {
        let differs = of(pairs, *sheet).any(|pair| {
            let (was, is) = pair.lines(true);
            let first = |lines: &Lines| lines.get(column).and_then(|line| line.first().cloned());
            first(was) != first(is)
        });
        if differs {
            return moved(LINE);
        }
    }
    for (sheet, row, column, _) in &needs.seen {
        // A new value takes away what parts of the old one look like.
        let mut shown = now.iter().filter(|window| window.sheet == *sheet);
        let Some(is) = shown
            .find_map(|window| window.runs(*row, *column))
            .flatten()
        else {
            continue;
        };
        match of(pairs, *sheet).find_map(|pair| pair.old.runs(*row, *column)) {
            Some(was) if was != Some(is) => return moved(LOOK),
            found => certain &= found.is_some(),
        }
    }
    for (sheet, row, column, wanted) in &needs.numbers {
        let mut both = of(pairs, *sheet);
        let both = both.find_map(|Pair { old, new, .. }| {
            let old = old.number(*row, *column)?;
            Some((old, new.number(*row, *column)?))
        });
        let Some((was, is)) = both else {
            certain = false;
            continue;
        };
        let differs = |wanted: &String| wanted != is.0.unwrap_or("General");
        if was != is || wanted.as_ref().is_some_and(differs) {
            return moved(NUMBER);
        }
    }
    for (sheet, area, wanted) in &needs.looks {
        let mut both = of(pairs, *sheet);
        let both = both.find_map(|Pair { old, new, .. }| {
            Some((old.looks(area, wanted)?, new.looks(area, wanted)?))
        });
        match both {
            Some((was, is)) if was != is => return moved(LOOK),
            found => certain &= found.is_some(),
        }
    }
    for (sheet, columns, which) in &needs.sizes {
        let mut both = of(pairs, *sheet);
        let both = both.find_map(|Pair { old, new, .. }| {
            Some((old.sizes(*columns, *which)?, new.sizes(*columns, *which)?))
        });
        match both {
            Some((was, is)) if was != is => return moved(SIZE),
            found => certain &= found.is_some(),
        }
    }
    Ok(certain)
}

/// Whether everything is as the person saw it. False if that can't be told from what the
/// server remembers, and then only the time of the last change can say it.
fn same(
    book: &Book,
    known: Option<&Tabs>,
    needs: &Needs,
    pairs: &[Pair<'_>],
    now: &[Window],
) -> Result<bool, Refusal> {
    let moved = |why: &'static str| Err(Refusal::Moved(why.into()));
    if let Some(known) = known {
        stand(book, known, needs, pairs)?;
    }
    for (sheet, row, column, expected) in &needs.seen {
        if content(now, *sheet, *row, *column).as_ref() != Some(expected) {
            return moved(CHANGED);
        }
    }
    for (sheet, area, emptied) in &needs.merged {
        let window = now.iter().find(|it| it.sheet == *sheet && it.area == *area);
        let held = window.into_iter().flat_map(|window| &window.cells);
        let first = (area.top, area.left);
        let mut held = held.filter(|(place, _)| **place != first && !emptied.contains(*place));
        if held.any(|(_, held)| held.content != CellContent::Empty) {
            let why = "only the first of merged cells keeps what it holds. Empty the others";
            return Err(Refusal::No(why.into()));
        }
    }
    // What would be removed has the better reason, so that comes first.
    let stays = stays(book, needs, pairs)?;
    let looks = looks_same(needs, pairs, now)?;
    Ok(known.is_some() && stays && looks && !needs.exact)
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

fn alike(wanted: &CellContent, found: &CellContent) -> bool {
    match (wanted, found) {
        (CellContent::Formula(a), CellContent::Formula(b)) => plain(a) == plain(b),
        // An empty text is no text.
        (CellContent::Text(text), CellContent::Empty) => text.is_empty(),
        (a, b) => a == b,
    }
}

fn text(content: &CellContent) -> String {
    match content {
        CellContent::Empty => String::new(),
        CellContent::Number(number) => number.to_string(),
        CellContent::Text(text) | CellContent::Error(text) => text.clone(),
        CellContent::Bool(true) => "TRUE".into(),
        CellContent::Bool(false) => "FALSE".into(),
        CellContent::Formula(text) => format!("={text}"),
        CellContent::Unreadable => "?".into(),
    }
}

/// What the edit has put into cells, and what else was there before it.
struct Sent {
    written: Vec<(String, Written)>,
    /// Areas that the person has open.
    open: Vec<(i64, Area)>,
    /// Others have changed something that the person saw.
    others: bool,
    /// Others have changed anything since the person has looked: what the sheets were called then, and
    /// what they saw.
    unseen: Option<(Arc<Tabs>, Vec<Arc<Window>>)>,
}

/// The format of numbers in a cell, `General` for none.
fn number(now: &[Window], cell: &Written) -> Option<String> {
    let mut shown = now.iter().filter(|window| window.sheet == cell.sheet);
    let (pattern, _) = shown.find_map(|window| window.number(cell.row, cell.column))?;
    Some(usual(pattern).to_owned())
}

fn usual(pattern: Option<&str>) -> &str {
    pattern.filter(|own| !own.is_empty()).unwrap_or("General")
}

impl Trip<'_> {
    async fn structure(&self) -> Result<Book> {
        structure(self.edit.state, self.connection, self.drive_file).await
    }

    fn is_in(&self, book: &Book) -> bool {
        let own = format!("{}@", self.mark);
        book.marks.iter().any(|(_, value)| value.starts_with(&own))
    }

    /// It is in the sheet. Reads the cells back and says which hold something else.
    async fn landed_sheet(&self, sent: Option<&Sent>) -> Result<EditedGoogle> {
        let answer = match self.reread(sent).await {
            Ok(answer) => answer,
            // It is in all the same. Only nobody has looked.
            Err(_) => EditedGoogle::Saved {
                revision: None,
                merged: true,
                checked: false,
                review: Vec::new(),
            },
        };
        self.edit.done(answer).await
    }

    async fn reread(&self, sent: Option<&Sent>) -> Result<EditedGoogle> {
        let state = self.edit.state;
        let (_, modified) = look(state, self.connection, self.drive_file).await?;
        let revision = modified.to_string();
        let Some(sent) = sent else {
            return Ok(EditedGoogle::Saved {
                revision: Some(revision),
                merged: true,
                checked: false,
                review: Vec::new(),
            });
        };
        let book = self.structure().await?;
        // What they have open, as far as it is still there.
        let open = sent.open.iter().copied();
        let mut areas: Vec<_> = open.filter(|area| fits(&book, area)).collect();
        let open = areas.len();
        for (_, cell) in &sent.written {
            let known =
                |(id, area): &(i64, Area)| *id == cell.sheet && area.holds(cell.row, cell.column);
            let place = (cell.sheet, one(cell.row, cell.column));
            if !areas.iter().any(known) && fits(&book, &place) {
                areas.push(place);
            }
        }
        let now = windows(state, self.connection, self.drive_file, &book, &areas).await?;
        let mut review = Vec::new();
        for (sheet, cell) in &sent.written {
            let found = content(&now, cell.sheet, cell.row, cell.column);
            let counts = matches!(cell.content, CellContent::Number(_));
            let meant = cell.number.as_deref().filter(|_| counts);
            let meant = meant.map(|number| usual(Some(number)).to_owned());
            // `20` for dollars is another amount if the cell shows euros by now.
            let other = !cell.formatted && meant.is_some() && number(&now, cell) != meant;
            let same = |found: &CellContent| alike(&cell.content, found);
            if !other && found.as_ref().is_some_and(same) {
                continue;
            }
            review.push(Review {
                yours: text(&cell.content),
                at: Some(Place::Cell {
                    sheet: sheet.clone(),
                    cell: grid::cell_name(cell.row, cell.column),
                }),
                now: found.as_ref().map(text),
                cell: Some(ReviewedCell {
                    yours: cell.content.clone(),
                    number: meant,
                    now: found.clone(),
                }),
            });
        }
        // The next edit starts from here.
        let google = self.edit.google;
        let revision = match &sent.unseen {
            None => {
                let known = names(&book);
                for window in now.into_iter().take(open) {
                    remember(state, google, &revision, &known, Arc::new(window));
                }
                revision
            }
            // They know of the others' changes only once they look again.
            Some((known, seen)) => {
                let revision = format!("{revision}{UNSEEN}");
                for old in seen {
                    let mut window = old.as_ref().clone();
                    for (_, cell) in sent.written.iter().filter(|(_, it)| it.sheet == old.sheet) {
                        let place = (cell.row, cell.column);
                        let found = content(&now, cell.sheet, cell.row, cell.column);
                        let found = found.unwrap_or_else(|| cell.content.clone());
                        let look = now.iter().filter(|_| cell.formatted);
                        let mut look = look.filter(|window| window.sheet == cell.sheet);
                        let look = look.find(|window| window.area.holds(cell.row, cell.column));
                        window.write(place, found, look);
                    }
                    remember(state, google, &revision, known, Arc::new(window));
                }
                revision
            }
        };
        Ok(EditedGoogle::Saved {
            revision: Some(revision),
            merged: sent.others || !review.is_empty(),
            checked: true,
            review,
        })
    }

    /// Each edit leaves its number in the spreadsheet. After a lost answer that is looked up
    /// first, and only once the lost request can't arrive any more is the edit sent again.
    /// That Google should refuse a number that is there already is one safety more.
    pub async fn edit_sheet(
        &self,
        fresh: bool,
        revision: Option<&str>,
        change: GoogleChange,
    ) -> Result<EditedGoogle> {
        let state = self.edit.state;
        let before = match self.edit.known().await? {
            Known::Done(answer) => return Ok(answer),
            Known::New if !fresh => return Err(expired()),
            Known::New => None,
            Known::Sent { at, .. } => Some(at),
        };
        let asked = revision.ok_or_else(|| Error::invalid("Say which revision you saw."))?;
        let book = self.structure().await?;
        let now = state.now();
        if self.is_in(&book) {
            if !self.edit.send(asked, before, now).await? {
                return Err(on_its_way());
            }
            return self.landed_sheet(None).await;
        }
        if before.is_some_and(|at| now < at + LATE_MS) {
            // It isn't there, and the earlier try can still arrive. Google should refuse the
            // same number twice, but nobody promises that.
            return Err(unknown());
        }
        if before.is_some_and(|at| now >= at + STALE_MS) {
            let (_, modified) = look(state, self.connection, self.drive_file).await?;
            let revision = modified.to_string();
            if revision != asked.trim_end_matches(UNSEEN) {
                // Somebody wrote since, and a later edit can have cleared its number away.
                return self.edit.done(EditedGoogle::Unsure { revision }).await;
            }
        }
        let number = i64::from(self.number());
        let value = format!("{}@{now}", self.mark);
        let own = self.mark.rsplit_once('-').map_or("", |(own, _)| own);
        let old = book.marks.iter().filter(|(_, value)| {
            let made = value
                .rsplit_once('@')
                .and_then(|(_, at)| at.parse::<i64>().ok());
            value.starts_with(own) && made.is_none_or(|made| made < now - STALE_MS)
        });
        let stale: Vec<i64> = old.map(|(id, _)| *id).collect();
        let (known, seen) = remembered(state, self.edit.google, asked);
        let mut plan = Plan::new(&book, (number, &value), &stale, known.clone());
        for step in steps(&change).map_err(refused)? {
            match plan.step(step) {
                Ok(()) => {}
                Err(Refusal::Moved(why)) => return Ok(moved(why)),
                Err(why) => return Err(refused(why)),
            }
        }
        let (requests, needs, written) = plan.written();
        let areas = wanted(&needs, &seen);
        if !areas.iter().all(|area| fits(&book, area)) {
            // The sheet has become smaller than what they saw of it.
            return Ok(moved(SHIFTED));
        }
        let found = windows(state, self.connection, self.drive_file, &book, &areas).await?;
        // Last, so that it counts whatever others did before. A revision that has the mark of unseen
        // changes is never the same as a time.
        let (_, modified) = look(state, self.connection, self.drive_file).await?;
        let unseen = modified.to_string() != asked;
        let open = seen.iter().map(|window| (window.sheet, window.area));
        let open = open.collect();
        let (then, windows) = (known.clone(), seen.clone());
        let compared = tokio::task::spawn_blocking(move || {
            let pairs = pairs(&windows, &found);
            let same = same(&book, then.as_deref(), &needs, &pairs, &found);
            let differs = |pair: &Pair<'_>| pair.rows.0 != pair.rows.1;
            (same, pairs.iter().any(differs))
        });
        let (same, others) = compared.await.map_err(anyhow::Error::from)?;
        match same {
            Ok(true) => {}
            Ok(_) if !unseen => {}
            Ok(_) => return Ok(moved("the document has changed since you opened it")),
            Err(Refusal::Moved(why)) => return Ok(moved(why)),
            Err(why) => return Err(refused(why)),
        }
        let sent = Sent {
            open,
            written,
            others,
            // Without anything that they saw, only the very version was good enough.
            unseen: known.filter(|_| unseen).map(|known| (known, seen)),
        };
        if !self.edit.send(asked, before, now).await? {
            return Err(on_its_way());
        }
        let adapter = crate::files::drive::google(state).await?;
        let call = call(self.connection, WRITE_MS);
        let body = json!({"requests": requests});
        let done = adapter.change_spreadsheet(&call, self.drive_file, &body);
        let Err(e) = done.await else {
            return self.landed_sheet(Some(&sent)).await;
        };
        if undone(e) && e != DriveError::Refused(400) {
            // An earlier try can still be under way, and then this one isn't the last word.
            if before.is_none() {
                self.edit.forget().await?;
            }
            return Err(unreached(e));
        }
        if self.is_in(&self.structure().await?) {
            return self.landed_sheet(Some(&sent)).await;
        }
        if undone(e) {
            if before.is_none() {
                self.edit.forget().await?;
            }
            return Err(unreached(e));
        }
        Err(unknown())
    }

    /// The same for every try of this edit, and hardly ever for another.
    fn number(&self) -> i32 {
        let digits = self.mark.rsplit('-').next().unwrap_or_default();
        let number = u32::from_str_radix(digits.get(..8).unwrap_or("1"), 16).unwrap_or(1);
        // Google wants it to be more than 0.
        i32::try_from(number >> 1).unwrap_or(1).max(1)
    }
}

fn moved(why: impl std::fmt::Display) -> EditedGoogle {
    EditedGoogle::Moved {
        revision: None,
        why: format!("That doesn't fit any more: {why}."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
            assert_eq!(alike(&formula(a), &formula(b)), same, "{a} and {b}");
        }
    }

    fn window(rows: u32) -> Window {
        let row = |row: u32| json!({"values": [{"userEnteredValue": {"numberValue": row}}]});
        let data = json!({"rowData": (0..rows).map(row).collect::<Vec<_>>()});
        let book = json!({"sheets": [{"properties": {"sheetId": 0}, "data": [data]}]});
        let area = Area {
            top: 0,
            left: 0,
            bottom: rows,
            right: 1,
        };
        let bytes = serde_json::to_vec(&book).unwrap();
        grid::read_windows(&bytes, &[(0, area)]).unwrap().remove(0)
    }

    /// Each time goes through the whole window, which can have 50,000 cells.
    #[test]
    fn a_hundred_steps_look_through_a_window_once() {
        let (seen, now) = ([Arc::new(window(100))], [window(100)]);
        let needs = Needs {
            kept: (0..100).map(|row| (0, false, (row, row + 1))).collect(),
            heads: vec![(0, 0); 100],
            ..Needs::default()
        };
        grid::WORKED_OUT.set(0);
        let pairs = pairs(&seen, &now);
        assert_eq!(looks_same(&needs, &pairs, &now), Ok(true));
        // Rows and columns, then and now.
        assert_eq!(grid::WORKED_OUT.get(), 4);
    }

    #[test]
    fn a_strip_was_seen_only_without_a_gap() {
        assert!(covers(vec![(5, 9), (0, 5)], 9));
        assert!(covers(vec![(0, 9), (2, 3)], 9));
        assert!(!covers(vec![(0, 4), (5, 9)], 9));
        assert!(!covers(vec![(1, 9)], 9));
        assert!(!covers(Vec::new(), 1));
    }
}
