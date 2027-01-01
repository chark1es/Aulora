//! Edits in the wire's words made to a file, one after another. If somebody else has saved
//! since, each is made to both versions: to the one it was written for, which shows whether
//! it is right at all, and to the current one, where its place has moved to.
use super::super::edit::{Changed, Refusal};
use super::{
    fit::{self, Drift, Fit, numbered},
    from_wire,
    view::limits,
};
use aulora_api::{
    documents::{Edits, GridEdit, Mark, PictureEdit, SheetEdit, SlideEdit, TextEdit, WordEdit},
    files::Format,
};
use aulora_documents::{CellEdit, Document, Edit, Format as Office, TextChange};
use aulora_pdf::Date;
use aulora_plain::{CsvEdit, CsvLimits, Grid, ImageEdit, ImageLimits, TextFile, TextLimits};
use std::collections::{BTreeSet, HashSet};

/// Each step writes the file anew and checks it. Cells and paragraphs that are only set
/// or typed in count as one, however many there are.
const STEPS: usize = 100;
const MANY: Refusal = Refusal::No(std::borrow::Cow::Borrowed(
    "those are too many changes at once",
));

fn no<T>(why: &'static str) -> Result<T, Refusal> {
    Err(Refusal::No(why.into()))
}

/// It was right where it was written, so the other version is why it isn't now.
fn moved(why: impl Into<Refusal>) -> Refusal {
    match why.into() {
        Refusal::No(why) | Refusal::Moved(why) => Refusal::Moved(why),
        Refusal::Busy => Refusal::Busy,
    }
}

fn typed(seen: String, start: usize, end: usize, text: String) -> TextChange {
    TextChange {
        seen,
        start,
        end,
        text,
    }
}

fn word(edit: WordEdit) -> Result<Edit, Refusal> {
    Ok(match edit {
        WordEdit::Type {
            paragraph,
            seen,
            start,
            end,
            new,
        } => Edit::Word {
            paragraph,
            change: typed(seen, start, end, new),
        },
        other => Edit::WordStructure(from_wire(other)?),
    })
}

fn sheet(edit: SheetEdit) -> Result<Edit, Refusal> {
    Ok(match edit {
        SheetEdit::Set {
            sheet,
            cell,
            seen,
            content,
            ..
        } => Edit::Cell(CellEdit {
            sheet,
            cell,
            seen: from_wire(seen)?,
            content: from_wire(content)?,
        }),
        other => Edit::SheetStructure(from_wire(other)?),
    })
}

/// The format of numbers that the cell had for whoever typed this one.
fn read_with(edit: &SheetEdit) -> Option<String> {
    match edit {
        SheetEdit::Set { number, .. } => number.clone(),
        _ => None,
    }
}

fn slide(edit: SlideEdit) -> Result<Edit, Refusal> {
    Ok(match edit {
        SlideEdit::Type {
            slide,
            text,
            paragraph,
            seen,
            start,
            end,
            new,
        } => Edit::Slide {
            slide,
            shape: text,
            paragraph,
            change: typed(seen, start, end, new),
        },
        other => Edit::SlideStructure(from_wire(other)?),
    })
}

/// What an edit is made to, if others elsewhere can be made in the same step.
fn place(edit: &Edit) -> Option<(String, [usize; 3])> {
    match edit {
        Edit::Word { paragraph, .. } => Some((String::new(), [*paragraph, 0, 0])),
        Edit::Slide {
            slide,
            shape,
            paragraph,
            ..
        } => Some((String::new(), [*slide, *shape, *paragraph])),
        Edit::Cell(cell) => {
            let name = format!("{}!{}", cell.sheet.to_lowercase(), cell.cell.to_uppercase());
            Some((name, [0; 3]))
        }
        _ => None,
    }
}

/// The edits in steps. In one, no edit moves the place of another.
fn steps(edits: Vec<Edit>) -> Vec<Vec<Edit>> {
    let mut steps: Vec<Vec<Edit>> = Vec::new();
    let mut taken = HashSet::new();
    for edit in edits {
        let place = place(&edit);
        let apart = |place| !taken.is_empty() && !taken.contains(place);
        match steps.last_mut() {
            Some(step) if place.as_ref().is_some_and(apart) => step.push(edit),
            _ => {
                taken.clear();
                steps.push(vec![edit]);
            }
        }
        taken.extend(place);
    }
    steps
}

fn apply(format: Office, bytes: &[u8], step: &[Edit]) -> Result<Changed, Refusal> {
    let done = Document::open(format, bytes, limits())?.apply(step)?;
    Ok(Changed {
        bytes: done.bytes,
        stale_charts: !done.stale_caches.is_empty(),
    })
}

fn office(
    format: Office,
    base: &[u8],
    head: Option<&[u8]>,
    edits: Vec<Edit>,
    // The format of numbers that each was read with, if that says what it means.
    read: &[Option<String>],
) -> Result<Changed, Refusal> {
    let steps = steps(edits);
    if steps.len() > STEPS {
        return Err(MANY);
    }
    let (mut own, mut theirs) = (base.to_vec(), None);
    if let Some(head) = head {
        theirs = Some((head.to_vec(), Fit::new(format, base, head).map_err(moved)?));
    }
    let (mut stale_charts, mut next) = (false, 0);
    for step in steps {
        let from = next;
        next += step.len();
        let read = read.get(from..next).unwrap_or_default();
        // Steps before it can have given the cell another one, so this comes in between.
        numbered(&own, &step, read)?;
        let done = apply(format, &own, &step)?;
        match &mut theirs {
            Some((theirs, fit)) => {
                let step = fit.step(&own, theirs, &step, read)?;
                let done = apply(format, theirs, &step).map_err(moved)?;
                stale_charts |= done.stale_charts;
                *theirs = done.bytes;
            }
            None => stale_charts |= done.stale_charts,
        }
        own = done.bytes;
    }
    Ok(Changed {
        bytes: theirs.map_or(own, |theirs| theirs.0),
        stale_charts,
    })
}

/// A time in UTC, from milliseconds since 1970.
fn date(at: i64) -> Date {
    let seconds = at.div_euclid(1000);
    let (days, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    // The civil calendar in eras of 400 years, each year starting in March.
    let days = days + 719_468;
    let (era, day) = (days.div_euclid(146_097), days.rem_euclid(146_097));
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    // Each is in range by now.
    let small = |n: i64| u8::try_from(n).unwrap_or_default();
    Date {
        year: u16::try_from(year).unwrap_or_default(),
        month: small(month),
        day: small(day),
        hour: small(rest / 3600),
        minute: small(rest / 60 % 60),
        second: small(rest % 60),
    }
}

/// What is drawn on a page. What is taken off goes to `gone`.
fn mark(
    mark: Mark,
    by: &str,
    at: i64,
    gone: &mut Vec<aulora_pdf::Gone>,
) -> Result<Option<aulora_pdf::Mark>, Refusal> {
    let (author, date) = (by.to_owned(), date(at));
    Ok(Some(match mark {
        Mark::Remove { page, name, text } => {
            gone.push(aulora_pdf::Gone { page, name, text });
            return Ok(None);
        }
        Mark::Highlight {
            page,
            quads,
            color,
            opacity,
            note,
            name,
        } => aulora_pdf::Mark::Highlight(aulora_pdf::Highlight {
            page,
            quads: from_wire(quads)?,
            color,
            opacity,
            author,
            note,
            date,
            name,
        }),
        Mark::Ink {
            page,
            strokes,
            width,
            color,
            opacity,
            note,
            name,
        } => aulora_pdf::Mark::Ink(aulora_pdf::Ink {
            page,
            strokes: from_wire(strokes)?,
            width,
            color,
            opacity,
            author,
            note,
            date,
            name,
        }),
        Mark::Comment {
            page,
            at,
            text,
            color,
            name,
        } => aulora_pdf::Mark::Comment(aulora_pdf::Comment {
            page,
            at: from_wire(at)?,
            text,
            color,
            author,
            date,
            name,
        }),
    }))
}

fn pdf(
    base: &[u8],
    head: Option<&[u8]>,
    marks: Vec<Mark>,
    by: &str,
    at: i64,
) -> Result<Changed, Refusal> {
    let mut gone = Vec::new();
    let marks = marks.into_iter();
    let marks = marks.filter_map(|one| mark(one, by, at, &mut gone).transpose());
    let marks = marks.collect::<Result<Vec<_>, _>>()?;
    let limits = aulora_pdf::Limits::default();
    let document = aulora_pdf::Document::open(base, limits)?;
    let seen = aulora_pdf::Seen {
        page_count: document.pages().len(),
        pages: document.pages().to_vec(),
    };
    let mut done = document.change(&seen, &marks, &gone)?;
    if let Some(head) = head {
        let current = aulora_pdf::Document::open(head, limits).map_err(moved)?;
        // What somebody takes off is known by its name and its text. What is new belongs to
        // what is under it, and that can be what somebody has filled in.
        let pages: BTreeSet<usize> = marks.iter().map(aulora_pdf::Mark::page).collect();
        let pages: Vec<usize> = pages.into_iter().collect();
        if !current.shows_same(&document, &pages).map_err(moved)? {
            return Err(Refusal::Moved("somebody changed that page".into()));
        }
        done = current.change(&seen, &marks, &gone).map_err(moved)?;
    }
    Ok(Changed {
        bytes: done.bytes,
        stale_charts: false,
    })
}

fn picture(base: &[u8], head: Option<&[u8]>, edits: Vec<PictureEdit>) -> Result<Changed, Refusal> {
    let mut picture = aulora_plain::Picture::open(base, ImageLimits::default())?;
    for edit in edits {
        let edit = match edit {
            PictureEdit::RotateRight => ImageEdit::RotateRight,
            PictureEdit::RotateLeft => ImageEdit::RotateLeft,
            PictureEdit::Crop {
                left,
                top,
                width,
                height,
            } => ImageEdit::Crop {
                left,
                top,
                width,
                height,
            },
        };
        picture.apply(0, edit)?;
    }
    if head.is_some() {
        // A part to keep means nothing in another picture.
        return Err(Refusal::Moved("somebody changed the picture".into()));
    }
    Ok(Changed {
        bytes: picture.save()?.bytes,
        stale_charts: false,
    })
}

/// A text, and the current one if it is another.
struct Texts {
    own: TextFile,
    theirs: Option<(TextFile, Drift)>,
}

impl Texts {
    fn open(base: &[u8], head: Option<&[u8]>) -> Result<Self, Refusal> {
        let limits = TextLimits {
            // A new column of a table is an edit in each row.
            edits: CsvLimits::default().rows,
            undo: 0,
            ..TextLimits::default()
        };
        let own = TextFile::open(base, limits)?;
        let theirs = head.map(|head| {
            let theirs = TextFile::open(head, limits).map_err(moved)?;
            let drift = Drift::between(own.text(), theirs.text());
            Ok::<_, Refusal>((theirs, drift))
        });
        let theirs = theirs.transpose()?;
        Ok(Self { own, theirs })
    }

    /// Makes edits that all count from the text as it is now.
    fn apply(&mut self, edits: &[aulora_plain::TextEdit]) -> Result<(), Refusal> {
        let before = self.own.text().len();
        // Places count in the text as it is before them.
        let there = self.theirs.as_ref().map(|(theirs, drift)| {
            let there = edits.iter().map(|edit| {
                let start = drift.place(self.own.text(), theirs.text(), edit)?;
                Ok(aulora_plain::TextEdit {
                    start,
                    end: start + edit.end - edit.start,
                    ..edit.clone()
                })
            });
            there.collect::<Result<Vec<_>, Refusal>>()
        });
        // What is wrong where it was written comes first.
        self.own.apply(0, edits)?;
        let (Some((theirs, drift)), Some(there)) = (&mut self.theirs, there) else {
            return Ok(());
        };
        let there = there?;
        let was = theirs.text().len();
        theirs.apply(0, &there).map_err(moved)?;
        match edits {
            [edit] => {
                let grown = |now: usize, before: usize| now as isize - before as isize;
                let own = grown(self.own.text().len(), before);
                let other = grown(theirs.text().len(), was);
                drift.edited(&(edit.start..edit.end), own, other);
            }
            _ => *drift = Drift::between(self.own.text(), theirs.text()),
        }
        Ok(())
    }

    fn done(self) -> Changed {
        let file = self.theirs.map_or(self.own, |theirs| theirs.0);
        Changed {
            bytes: file.to_bytes(),
            stale_charts: false,
        }
    }
}

fn text(base: &[u8], head: Option<&[u8]>, edits: Vec<TextEdit>) -> Result<Changed, Refusal> {
    let mut texts = Texts::open(base, head)?;
    for edit in edits {
        texts.apply(&[aulora_plain::TextEdit {
            start: edit.start,
            end: edit.end,
            seen: edit.seen,
            text: edit.new,
        }])?;
    }
    Ok(texts.done())
}

const COLUMNS: &str = "somebody changed the columns";

/// Whether an edit of a table means the same in one that isn't the same any more. The lines around
/// a place say nothing of its columns, and a row can be on several of them.
fn same_rows(edit: &CsvEdit, own: &Grid, theirs: &Grid, drift: &Drift) -> Result<(), Refusal> {
    let no = |why: &'static str| Err(Refusal::Moved(why.into()));
    // All of the row is there as it was, and it is a row there too.
    let kept = |row: usize| {
        let stretch = own.stretch(row).filter(|stretch| !stretch.is_empty());
        stretch.is_some_and(|stretch| {
            let there = drift.find(&stretch);
            there.is_ok_and(|at| theirs.is_row(&(at..at + stretch.len())))
        })
    };
    match edit {
        CsvEdit::Set { row, .. } | CsvEdit::RemoveRow { row } if !kept(*row) => {
            no("somebody changed or removed that row")
        }
        CsvEdit::Set { .. } | CsvEdit::RemoveRow { .. } => Ok(()),
        CsvEdit::InsertRow { row, .. } => {
            let first = |grid: &Grid| -> Vec<String> {
                let fields = grid.row(0).into_iter().flatten();
                fields.map(|field| field.value.clone()).collect()
            };
            if own.column_count() != theirs.column_count() || first(own) != first(theirs) {
                return no(COLUMNS);
            }
            // It goes in front of that one, or behind the last.
            let last = own.row_count().checked_sub(1);
            if !last.is_some_and(|last| kept(*row.min(&last))) {
                return no("somebody changed the rows there");
            }
            Ok(())
        }
        // It goes through every row, also those that whoever made it hasn't seen.
        CsvEdit::InsertColumn { .. } | CsvEdit::RemoveColumn { .. } => {
            no("somebody changed other rows, and a column goes through all of them")
        }
    }
}

fn grid(base: &[u8], head: Option<&[u8]>, edits: Vec<GridEdit>) -> Result<Changed, Refusal> {
    if edits.len() > STEPS {
        return Err(MANY);
    }
    let mut texts = Texts::open(base, head)?;
    let read = |file: &TextFile, delimiter| {
        Grid::read(file.text(), delimiter, CsvLimits::default()).map_err(Refusal::from)
    };
    // It is told from the file as it was. In the middle of these edits nobody could tell.
    let delimiter = Some(read(&texts.own, None)?.delimiter);
    if let Some((theirs, _)) = &texts.theirs
        && Some(read(theirs, None).map_err(moved)?.delimiter) != delimiter
    {
        return Err(Refusal::Moved(COLUMNS.into()));
    }
    for edit in edits {
        let edit = match edit {
            GridEdit::Set {
                row,
                column,
                seen,
                value,
            } => CsvEdit::Set {
                row,
                column,
                seen,
                value,
            },
            GridEdit::InsertRow { row, values } => CsvEdit::InsertRow { row, values },
            GridEdit::RemoveRow { row } => CsvEdit::RemoveRow { row },
            GridEdit::InsertColumn { column } => CsvEdit::InsertColumn { column },
            GridEdit::RemoveColumn { column } => CsvEdit::RemoveColumn { column },
        };
        let own = read(&texts.own, delimiter)?;
        let plan = own.plan(texts.own.text(), &edit)?;
        if let Some((theirs, drift)) = &texts.theirs
            && !drift.is_none()
        {
            let theirs = read(theirs, delimiter).map_err(moved)?;
            same_rows(&edit, &own, &theirs, drift)?;
        }
        texts.apply(&plan)?;
    }
    if let Some((theirs, _)) = &texts.theirs
        && !read(theirs, delimiter)
            .map_err(moved)?
            .is_clear(theirs.text())
    {
        return Err(Refusal::Moved(COLUMNS.into()));
    }
    Ok(texts.done())
}

fn all<T, U>(edits: Vec<T>, one: fn(T) -> Result<U, Refusal>) -> Result<Vec<U>, Refusal> {
    edits.into_iter().map(one).collect()
}

/// Whether these edits may make one version of two: they were made for `side`, and take over what
/// `other` has. Whatever says something about other places has to say the same in both.
pub(super) fn mixed(
    format: Format,
    side: &[u8],
    other: &[u8],
    edits: &Edits,
) -> Result<(), Refusal> {
    match (format, edits) {
        (Format::Xlsx, Edits::Workbook(edits)) => {
            fit::mixed(side, other, &all(edits.clone(), sheet)?)
        }
        // Texts, slides and marks bring everything along that they are.
        _ => Ok(()),
    }
}

/// Makes the edits, all of them or none.
pub(super) fn change(
    format: Format,
    base: &[u8],
    head: Option<&[u8]>,
    edits: Edits,
    by: &str,
    at: i64,
) -> Result<Changed, Refusal> {
    match (format, edits) {
        (Format::Docx, Edits::Word(edits)) => {
            office(Office::Docx, base, head, all(edits, word)?, &[])
        }
        (Format::Xlsx, Edits::Workbook(edits)) => {
            let read: Vec<Option<String>> = edits.iter().map(read_with).collect();
            office(Office::Xlsx, base, head, all(edits, sheet)?, &read)
        }
        (Format::Pptx, Edits::Deck(edits)) => {
            office(Office::Pptx, base, head, all(edits, slide)?, &[])
        }
        (Format::Pdf, Edits::Pdf(marks)) => pdf(base, head, marks, by, at),
        (Format::Png | Format::Jpeg | Format::Webp, Edits::Picture(edits)) => {
            picture(base, head, edits)
        }
        (Format::Text, Edits::Text(edits)) => text(base, head, edits),
        (Format::Text, Edits::Grid(edits)) => grid(base, head, edits),
        _ => no("those changes are for another kind of file"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_date_is_that_of_the_calendar() {
        let read = |at: i64| {
            let d = date(at);
            (d.year, d.month, d.day, d.hour, d.minute, d.second)
        };
        assert_eq!(read(0), (1970, 1, 1, 0, 0, 0));
        assert_eq!(read(951_827_696_789), (2000, 2, 29, 12, 34, 56));
        assert_eq!(read(1_798_416_000_000), (2026, 12, 28, 0, 0, 0));
        assert_eq!(read(1_772_323_199_999), (2026, 2, 28, 23, 59, 59));
    }

    #[test]
    fn edits_of_different_places_are_one_step() {
        let set = |cell: &str| {
            Edit::Cell(CellEdit {
                sheet: "A".into(),
                cell: cell.into(),
                seen: aulora_documents::CellContent::Empty,
                content: aulora_documents::CellContent::Bool(true),
            })
        };
        let alone = || {
            Edit::SheetStructure(aulora_documents::SheetEdit::InsertRows {
                sheet: "A".into(),
                rows: "1".into(),
            })
        };
        let sizes =
            |edits: Vec<Edit>| -> Vec<usize> { steps(edits).iter().map(Vec::len).collect() };
        assert_eq!(sizes(vec![set("A1"), set("B1"), set("C1")]), [3]);
        // The second to the same cell sees what the first has set.
        assert_eq!(
            sizes(vec![set("A1"), set("B1"), set("a1"), set("B1")]),
            [2, 2]
        );
        assert_eq!(
            sizes(vec![set("A1"), alone(), alone(), set("A1"), set("B1")]),
            [1, 1, 1, 2]
        );
        assert!(steps(Vec::new()).is_empty());
    }
}
