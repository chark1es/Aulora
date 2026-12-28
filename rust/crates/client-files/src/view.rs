//! Fetching what a file holds, one part after another. The requests are the wire's own.
use aulora_api::{
    Id,
    documents::Content,
    files::{GoogleContent, GoogleTab, ReadGoogle, View, Viewed},
};

/// How often a Google document may change under a reading before it is given up.
const TRIES: u32 = 5;
/// The most cells of a Google Sheet that one request may ask for.
const CELLS: u32 = 50_000;

/// An answer that doesn't belong here. Ask again from the beginning.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Odd;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Show what is there, and ask for the next one.
    More,
    Done,
    /// The document has changed. What was there is gone, and it begins again.
    Again,
}

fn add(all: &mut Option<Content>, next: Content) -> Result<(), Odd> {
    match all {
        Some(all) => all.join(next).then_some(()).ok_or(Odd),
        None => {
            *all = Some(next);
            Ok(())
        }
    }
}

/// One version of a file. A version never changes, so its parts always fit.
#[derive(Clone, Debug)]
pub struct Reading {
    file: Id,
    revision: i64,
    got: usize,
    parts: Option<usize>,
    content: Option<Content>,
}

impl Reading {
    pub fn new(file: Id, revision: i64) -> Self {
        Self {
            file,
            revision,
            got: 0,
            parts: None,
            content: None,
        }
    }

    pub fn revision(&self) -> i64 {
        self.revision
    }

    /// `None` once everything is there. One at a time.
    pub fn next(&self) -> Option<View> {
        let left = self.parts.is_none_or(|parts| self.got < parts);
        left.then(|| View {
            file: self.file.clone(),
            revision: self.revision,
            part: self.got,
        })
    }

    pub fn take(&mut self, answer: Viewed) -> Result<Step, Odd> {
        let same = self.parts.is_none_or(|parts| parts == answer.parts);
        if answer.revision != self.revision || !same || self.got >= answer.parts {
            return Err(Odd);
        }
        add(&mut self.content, answer.content)?;
        (self.got, self.parts) = (self.got + 1, Some(answer.parts));
        Ok(if self.got < answer.parts {
            Step::More
        } else {
            Step::Done
        })
    }

    /// What is there so far. The parts are in the order of the file.
    pub fn content(&self) -> Option<&Content> {
        self.content.as_ref()
    }

    /// The same for whoever needs no more of it.
    pub fn finish(self) -> Option<Content> {
        self.content
    }

    /// Parts that are there, and all of them once that is known.
    pub fn progress(&self) -> (usize, Option<usize>) {
        (self.got, self.parts)
    }
}

/// A tab of a Google Doc, or a presentation. For a spreadsheet use [`cells`], since nobody
/// reads all of one at once.
#[derive(Clone, Debug)]
pub struct Google {
    google: Id,
    tab: Option<String>,
    got: usize,
    changes: u32,
    answer: Option<Seen>,
}

/// What the parts so far say.
#[derive(Clone, Debug)]
pub struct Seen {
    /// An edit names it.
    pub revision: String,
    pub can_edit: bool,
    pub tabs: Vec<GoogleTab>,
    pub tab: String,
    pub content: Content,
    parts: usize,
}

impl Google {
    pub fn new(google: Id, tab: Option<String>) -> Self {
        Self {
            google,
            tab,
            got: 0,
            changes: 0,
            answer: None,
        }
    }

    pub fn next(&self) -> Option<ReadGoogle> {
        let left = self
            .answer
            .as_ref()
            .is_none_or(|seen| self.got < seen.parts);
        (left && self.changes < TRIES).then(|| ReadGoogle {
            google: self.google.clone(),
            tab: self.tab.clone(),
            range: None,
            revision: self.answer.as_ref().map(|seen| seen.revision.clone()),
            part: self.got,
        })
    }

    /// After [`Step::Again`] there can be no next request: then others write there all the
    /// time, and the person can ask once more themselves.
    pub fn take(&mut self, answer: GoogleContent) -> Result<Step, Odd> {
        let part = self.got;
        match &mut self.answer {
            Some(seen) if seen.revision != answer.revision => {
                (self.answer, self.got) = (None, 0);
                self.changes += 1;
                return Ok(Step::Again);
            }
            Some(seen) => {
                if part >= seen.parts || !seen.content.join(answer.content) {
                    return Err(Odd);
                }
            }
            None => {
                self.answer = Some(Seen {
                    revision: answer.revision,
                    can_edit: answer.can_edit,
                    tabs: answer.tabs,
                    tab: answer.tab,
                    content: answer.content,
                    parts: answer.parts,
                });
            }
        }
        self.got += 1;
        Ok(match self.next() {
            Some(_) => Step::More,
            None => Step::Done,
        })
    }

    pub fn seen(&self) -> Option<&Seen> {
        self.answer.as_ref()
    }
}

/// The letters of a column, of which the first is 0.
fn letters(mut column: u32) -> String {
    let mut name = Vec::new();
    loop {
        name.push(b'A' + (column % 26) as u8);
        match (column / 26).checked_sub(1) {
            Some(rest) => column = rest,
            None => break,
        }
    }
    name.iter().rev().map(|b| char::from(*b)).collect()
}

/// Asks for the cells of a Google Sheet that are in view. `rows` and `columns` are how many
/// from `top` and `left` on, counted from zero, and `size` is that of the sheet. More than
/// Google gives at once becomes fewer rows. `None` if nothing of it is in the sheet.
pub fn cells(
    google: &Id,
    sheet: &str,
    (top, left): (u32, u32),
    (rows, columns): (u32, u32),
    size: (u32, u32),
) -> Option<ReadGoogle> {
    let columns = columns.min(size.1.checked_sub(left)?).min(CELLS);
    if columns == 0 {
        return None;
    }
    let rows = rows.min(size.0.checked_sub(top)?).min(CELLS / columns);
    if rows == 0 {
        return None;
    }
    let first = format!("{}{}", letters(left), top + 1);
    let last = format!("{}{}", letters(left + columns - 1), top + rows);
    Some(ReadGoogle {
        google: google.clone(),
        tab: Some(sheet.to_owned()),
        range: Some(format!("{first}:{last}")),
        revision: None,
        part: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::documents::Grid;

    fn id() -> Id {
        Id::new("f1").unwrap()
    }

    fn rows(content: Option<&Content>) -> Vec<String> {
        match content {
            Some(Content::Grid(grid)) => grid.rows.concat(),
            None => Vec::new(),
            other => panic!("{other:?}"),
        }
    }

    fn part(row: &str, parts: usize) -> Viewed {
        Viewed {
            revision: 7,
            parts,
            content: grid(row),
        }
    }

    fn grid(row: &str) -> Content {
        Content::Grid(Grid {
            rows: vec![vec![row.into()]],
        })
    }

    #[test]
    fn the_parts_of_a_version_come_together_in_order() {
        let mut reading = Reading::new(id(), 7);
        assert_eq!(reading.next().unwrap().part, 0);
        assert_eq!(reading.take(part("a", 2)), Ok(Step::More));
        assert_eq!(rows(reading.content()), ["a"]);
        assert_eq!(reading.next().unwrap().part, 1);
        assert_eq!(reading.take(part("b", 2)), Ok(Step::Done));
        assert!(reading.next().is_none());
        assert_eq!(rows(reading.content()), ["a", "b"]);
        assert_eq!(reading.progress(), (2, Some(2)));
        assert_eq!(reading.take(part("c", 2)), Err(Odd));
    }

    #[test]
    fn an_answer_about_something_else_changes_nothing() {
        let mut reading = Reading::new(id(), 7);
        reading.take(part("a", 2)).unwrap();
        let mut other = part("b", 2);
        other.revision = 8;
        assert_eq!(reading.take(other), Err(Odd));
        assert_eq!(reading.take(part("b", 3)), Err(Odd));
        let mut picture = part("b", 2);
        picture.content = Content::Pdf(aulora_api::documents::Pdf::default());
        assert_eq!(reading.take(picture), Err(Odd));
        assert_eq!(rows(reading.content()), ["a"]);
    }

    fn google(revision: &str, row: &str) -> GoogleContent {
        GoogleContent {
            revision: revision.into(),
            can_edit: true,
            tabs: Vec::new(),
            tab: "t.0".into(),
            parts: 2,
            content: grid(row),
        }
    }

    #[test]
    fn a_google_document_that_changes_is_read_from_its_beginning() {
        let mut reading = Google::new(id(), None);
        assert_eq!(reading.next().unwrap().revision, None);
        assert_eq!(reading.take(google("r1", "a")), Ok(Step::More));
        assert_eq!(reading.next().unwrap().revision.as_deref(), Some("r1"));
        assert_eq!(reading.take(google("r2", "b")), Ok(Step::Again));
        assert!(reading.seen().is_none());
        assert_eq!(reading.next().unwrap().part, 0);
        assert_eq!(reading.take(google("r2", "a")), Ok(Step::More));
        assert_eq!(reading.take(google("r2", "b")), Ok(Step::Done));
        let seen = reading.seen().unwrap();
        assert_eq!((seen.revision.as_str(), seen.can_edit), ("r2", true));
        assert_eq!(rows(Some(&seen.content)), ["a", "b"]);
        // Somebody who never stops writing isn't followed for ever.
        let mut reading = Google::new(id(), None);
        for round in 0..TRIES {
            reading.take(google(&format!("a{round}"), "a")).unwrap();
            assert_eq!(reading.take(google("b", "b")), Ok(Step::Again));
        }
        assert!(reading.next().is_none());
    }

    #[test]
    fn only_cells_that_there_are_are_asked_for() {
        let ask = |at, count, size| cells(&id(), "Plan", at, count, size);
        let range = |at, count, size| ask(at, count, size).unwrap().range.unwrap();
        assert_eq!(range((0, 0), (200, 26), (1000, 26)), "A1:Z200");
        assert_eq!(range((990, 25), (200, 26), (1000, 28)), "Z991:AB1000");
        assert_eq!(range((0, 0), (9999, 100), (1 << 20, 100)), "A1:CV500");
        assert!(ask((1000, 0), (1, 1), (1000, 26)).is_none());
        assert!(ask((0, 27), (1, 1), (1000, 26)).is_none());
    }
}
