//! Google Sheets: reading a window of one, and an edit with a look before and after it.
//!
//! Google has no revisions here. Whoever writes last wins, and nobody is told. So the
//! server compares what the person saw with what is there right before it writes, and what
//! it wrote with what is there right after. Between those moments something can still be
//! overwritten without a word.
use super::{
    KEPT, KEPT_MS, READ_MS, Trip, WRITE_MS, call,
    cells::{Needs, Plan, Written},
    expired,
    grid::{self, Area, Book, Window},
    journal::Known,
    on_its_way,
    plan::STEPS,
    refused, throttle, unknown, unreached,
};
use crate::{
    Caller, Error, Result, State,
    files::{
        edit::Refusal,
        engines::{align, nearly},
        native::{Entry, look},
    },
};
use aulora_api::{
    Id,
    documents::{CellContent, Content, Edits, SheetEdit},
    files::{EditedGoogle, GoogleChange, GoogleContent, GoogleTab, Place, ReadGoogle, Review},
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

const SHIFTED: &str = "somebody added or removed rows or columns there";
const CHANGED: &str = "somebody changed what one of the cells holds";

/// A window that is kept in memory as somebody saw it.
pub(in crate::files) struct Kept {
    google: Id,
    revision: String,
    at: i64,
    window: Arc<Window>,
}

/// All that they saw of this revision, latest first.
fn remembered(state: &State, google: &Id, revision: &str) -> Vec<Arc<Window>> {
    let mut kept = crate::files::hold(&state.files().windows);
    let now = state.now();
    kept.retain(|one| one.at > now - KEPT_MS);
    let found = kept.iter().rev();
    let found = found.filter(|one| one.google == *google && one.revision == revision);
    found.map(|one| one.window.clone()).collect()
}

fn remember(state: &State, google: &Id, revision: &str, window: Arc<Window>) {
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
    remember(state, &entry.id, &revision, window.clone());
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
        .collect();
    let old = seen.iter().filter(|window| named.contains(&window.sheet));
    let mut areas: Vec<(i64, Area)> = old.map(|window| (window.sheet, window.area)).collect();
    for (sheet, row, column, _) in &needs.seen {
        let known = |(id, area): &(i64, Area)| id == sheet && area.holds(*row, *column);
        if !areas.iter().any(known) {
            areas.push((*sheet, one(*row, *column)));
        }
    }
    areas.extend(needs.merged.iter().copied());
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

fn content(windows: &[Window], sheet: i64, row: u32, column: u32) -> Option<CellContent> {
    let mut found = windows.iter();
    let found = found.find(|window| window.sheet == sheet && window.area.holds(row, column));
    found.map(|window| window.content(row, column))
}

/// How it is found again where a line of a window was. `None` if the window doesn't show
/// it, and false if it isn't where it was.
fn stayed(old: &Window, new: &Window, columns: bool, line: u32) -> Option<bool> {
    let (from, to) = match columns {
        true => (old.area.left, old.area.right),
        false => (old.area.top, old.area.bottom),
    };
    if !(from..to).contains(&line) {
        return None;
    }
    let (was, now) = (old.lines(columns), new.lines(columns));
    let place = (line - from) as usize;
    Some(nearly(&align(&was, &now), now.len())[place] == Some(place))
}

/// Whether everything is as the person saw it. False if that can't be told from what the
/// server remembers, and then only the time of the last change can say it.
fn same(needs: &Needs, seen: &[Arc<Window>], now: &[Window]) -> Result<bool, Refusal> {
    let moved = |why: &'static str| Err(Refusal::Moved(why.into()));
    let mut certain = true;
    for (lines, columns) in [(&needs.rows, false), (&needs.columns, true)] {
        for (sheet, line) in lines {
            let pairs = seen
                .iter()
                .filter(|old| old.sheet == *sheet)
                .filter_map(|old| {
                    let same = |new: &&Window| new.sheet == old.sheet && new.area == old.area;
                    stayed(old, now.iter().find(same)?, columns, *line)
                });
            let found: Vec<bool> = pairs.collect();
            if found.contains(&false) {
                return moved(SHIFTED);
            }
            certain &= !found.is_empty();
        }
    }
    for (sheet, row, column, expected) in &needs.seen {
        if content(now, *sheet, *row, *column).as_ref() != Some(expected) {
            return moved(CHANGED);
        }
    }
    for (sheet, area) in &needs.merged {
        let window = now.iter().find(|it| it.sheet == *sheet && it.area == *area);
        let held = window.into_iter().flat_map(|window| &window.cells);
        let mut held = held.filter(|(place, _)| **place != (area.top, area.left));
        if held.any(|(_, held)| held.content != CellContent::Empty) {
            let why = "only the first of merged cells keeps what it holds. Empty the others";
            return Err(Refusal::No(why.into()));
        }
    }
    Ok(certain)
}

/// Google can write a formula in its own way, such as with capitals.
fn alike(wanted: &CellContent, found: &CellContent) -> bool {
    let plain = |text: &str| -> String {
        let letters = text.chars().filter(|c| !c.is_whitespace());
        letters.flat_map(char::to_uppercase).collect()
    };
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
        let there = |(sheet, area): &(i64, Area)| {
            let mut sheets = book.sheets.iter().filter(|info| info.id == *sheet);
            sheets.any(|info| area.bottom <= info.rows && area.right <= info.columns)
        };
        let mut areas: Vec<_> = sent.open.iter().copied().filter(there).collect();
        let open = areas.len();
        for (_, cell) in &sent.written {
            let known =
                |(id, area): &(i64, Area)| *id == cell.sheet && area.holds(cell.row, cell.column);
            let place = (cell.sheet, one(cell.row, cell.column));
            if !areas.iter().any(known) && there(&place) {
                areas.push(place);
            }
        }
        let now = windows(state, self.connection, self.drive_file, &book, &areas).await?;
        let mut review = Vec::new();
        for (sheet, cell) in &sent.written {
            let found = content(&now, cell.sheet, cell.row, cell.column);
            if found
                .as_ref()
                .is_some_and(|found| alike(&cell.content, found))
            {
                continue;
            }
            review.push(Review {
                yours: text(&cell.content),
                at: Some(Place::Cell {
                    sheet: sheet.clone(),
                    cell: grid::cell_name(cell.row, cell.column),
                }),
                now: found.as_ref().map(text),
            });
        }
        // The next edit starts from here.
        for window in now.into_iter().take(open) {
            remember(state, self.edit.google, &revision, Arc::new(window));
        }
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
            if revision != asked {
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
        let mut plan = Plan::new(&book, (number, &value), &stale);
        for step in steps(&change).map_err(refused)? {
            match plan.step(step) {
                Ok(()) => {}
                Err(Refusal::Moved(why)) => return Ok(moved(why)),
                Err(why) => return Err(refused(why)),
            }
        }
        let (requests, needs, written) = plan.written();
        let seen = remembered(state, self.edit.google, asked);
        let areas = wanted(&needs, &seen);
        let found = windows(state, self.connection, self.drive_file, &book, &areas).await?;
        match same(&needs, &seen, &found) {
            Ok(true) => {}
            Ok(false) => {
                let (_, modified) = look(state, self.connection, self.drive_file).await?;
                if modified.to_string() != asked {
                    return Ok(moved("the document has changed since you opened it"));
                }
            }
            Err(Refusal::Moved(why)) => return Ok(moved(why)),
            Err(why) => return Err(refused(why)),
        }
        let open = seen.iter().map(|window| (window.sheet, window.area));
        let others = seen.iter().any(|old| {
            let mut now = found.iter();
            let now = now.find(|new| (new.sheet, new.area) == (old.sheet, old.area));
            now.is_some_and(|new| new.lines(false) != old.lines(false))
        });
        let sent = Sent {
            open: open.collect(),
            written,
            others,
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
