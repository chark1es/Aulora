//! Marks placed on an open file and not saved yet, with undo. Saving writes
//! them all as one update, however long they took to make, and undoing them all
//! gives back the file as it was opened.

use crate::mark::{self, Mark, Seen};
use crate::{Applied, Document, Flatten, Flattened, Limits, Refusal};

enum Step {
    Added(Mark),
    /// Where it stood among the others, too.
    Removed(usize, Mark),
}

struct Group {
    id: u64,
    steps: Vec<Step>,
}

pub struct Session<'a> {
    document: Document<'a>,
    marks: Vec<Mark>,
    past: Vec<Group>,
    future: Vec<Group>,
}

impl<'a> Session<'a> {
    pub fn new(document: Document<'a>) -> Self {
        Self {
            document,
            marks: Vec::new(),
            past: Vec::new(),
            future: Vec::new(),
        }
    }

    pub fn document(&self) -> &Document<'a> {
        &self.document
    }

    /// The marks not saved yet, in the order they are drawn.
    pub fn marks(&self) -> &[Mark] {
        &self.marks
    }

    fn step(&mut self, group: u64, step: Step) {
        self.future.clear();
        match self.past.last_mut().filter(|last| last.id == group) {
            Some(last) => last.steps.push(step),
            None => self.past.push(Group {
                id: group,
                steps: vec![step],
            }),
        }
    }

    /// Adds a mark as a step of the undo group `group`.
    pub fn add(&mut self, group: u64, mark: Mark) -> Result<(), Refusal> {
        let page = self.document.pages.get(mark.page());
        mark::one(&mark, page.ok_or(Refusal("no such page"))?)?;
        let same = |m: &Mark| m.page() == mark.page() && m.name() == mark.name();
        if self.marks.iter().any(same) {
            return Err(mark::NAME_TAKEN);
        }
        self.marks.push(mark.clone());
        self.step(group, Step::Added(mark));
        Ok(())
    }

    /// Takes away a mark that isn't saved yet.
    pub fn remove(&mut self, group: u64, page: usize, name: &str) -> Result<(), Refusal> {
        let found = |m: &Mark| m.page() == page && m.name() == name;
        let at = self.marks.iter().position(found);
        let at = at.ok_or(Refusal("there is no such mark to remove"))?;
        let mark = self.marks.remove(at);
        self.step(group, Step::Removed(at, mark));
        Ok(())
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// Takes back the last group. False if there is none.
    pub fn undo(&mut self) -> bool {
        let Some(group) = self.past.pop() else {
            return false;
        };
        for step in group.steps.iter().rev() {
            match step {
                Step::Added(_) => drop(self.marks.pop()),
                Step::Removed(at, mark) => self.marks.insert(*at, mark.clone()),
            }
        }
        self.future.push(group);
        true
    }

    /// Makes the last group taken back again. False if there is none.
    pub fn redo(&mut self) -> bool {
        let Some(group) = self.future.pop() else {
            return false;
        };
        for step in &group.steps {
            match step {
                Step::Added(mark) => self.marks.push(mark.clone()),
                Step::Removed(at, _) => drop(self.marks.remove(*at)),
            }
        }
        self.past.push(group);
        true
    }

    /// The file with the marks in it.
    pub fn save(&self) -> Result<Applied, Refusal> {
        let pages = self.document.pages();
        let seen = Seen {
            page_count: pages.len(),
            pages: pages.to_vec(),
        };
        self.document.annotate(&seen, &self.marks)
    }

    /// A copy with the marks, and the annotations there were, drawn into its
    /// pages.
    pub fn export(&self, asked: Flatten, limits: Limits) -> Result<Flattened, Refusal> {
        let saved = self.save()?.bytes;
        Document::open(&saved, limits)?.flatten(asked)
    }
}
