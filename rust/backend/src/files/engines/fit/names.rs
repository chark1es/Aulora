//! Slides and sheets of two versions, each by its name here. One that is in both has the same
//! name in both.
//!
//! The names are the numbers in the files only at first. What an edit adds is added to both, and
//! gets a number of its own in each, which something else can have in the other.
use aulora_documents::Mark;

pub(super) struct Names {
    own: Vec<String>,
    theirs: Vec<String>,
    added: usize,
}

impl Names {
    pub(super) fn new(own: &[Mark], theirs: &[Mark]) -> Self {
        let named = |(at, mark): (usize, &Mark)| {
            let same = own.iter().any(|own| own.is(mark));
            // Another one can have got the number of one that was removed.
            match same {
                true => mark.number.clone(),
                false => format!("{at} came"),
            }
        };
        Self {
            theirs: theirs.iter().enumerate().map(named).collect(),
            own: own.iter().map(|own| own.number.clone()).collect(),
            added: 0,
        }
    }

    /// Where one of the first version is in the other, if there is no doubt.
    pub(super) fn place(&self, at: usize) -> Option<usize> {
        let name = self.own.get(at).filter(|name| !name.is_empty())?;
        let once = |list: &[String]| {
            let mut found = list.iter().enumerate().filter(|(_, own)| *own == name);
            let (at, _) = found.next()?;
            found.next().is_none().then_some(at)
        };
        once(&self.own)?;
        once(&self.theirs)
    }

    /// Whether both have the same ones in the same order.
    pub(super) fn agree(&self) -> bool {
        self.own == self.theirs
    }

    pub(super) fn count(&self) -> (usize, usize) {
        (self.own.len(), self.theirs.len())
    }

    // Each takes the place in both. One that isn't there is refused when the edit is made.

    pub(super) fn add(&mut self, own: usize, theirs: usize) {
        let name = format!("new {}", self.added);
        self.added += 1;
        for (list, at) in [(&mut self.own, own), (&mut self.theirs, theirs)] {
            if at <= list.len() {
                list.insert(at, name.clone());
            }
        }
    }

    pub(super) fn remove(&mut self, own: usize, theirs: usize) {
        for (list, at) in [(&mut self.own, own), (&mut self.theirs, theirs)] {
            if at < list.len() {
                list.remove(at);
            }
        }
    }

    /// From one place to another, in both.
    pub(super) fn shift(&mut self, from: (usize, usize), to: (usize, usize)) {
        for (list, from, to) in [
            (&mut self.own, from.0, to.0),
            (&mut self.theirs, from.1, to.1),
        ] {
            if from < list.len() && to < list.len() {
                let name = list.remove(from);
                list.insert(to, name);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marks(list: &[(&str, Option<&str>)]) -> Vec<Mark> {
        let each = list.iter().map(|(number, made)| Mark {
            number: (*number).into(),
            made: made.map(Into::into),
        });
        each.collect()
    }

    #[test]
    fn one_with_the_number_of_another_is_not_that_one() {
        let own = marks(&[("1", Some("a")), ("2", Some("b")), ("3", None)]);
        let theirs = marks(&[("3", Some("c")), ("2", Some("z")), ("1", Some("a"))]);
        let mut names = Names::new(&own, &theirs);
        assert_eq!(
            [0, 1, 2, 3].map(|at| names.place(at)),
            [Some(2), None, Some(0), None]
        );
        names.add(0, 3);
        assert_eq!((names.place(0), names.place(1)), (Some(3), Some(2)));
        names.remove(1, 2);
        assert_eq!((names.place(0), names.count()), (Some(2), (3, 3)));
        names.shift((0, 2), (2, 0));
        assert_eq!(names.place(2), Some(0));
        let twice = marks(&[("1", None), ("1", None)]);
        assert_eq!(Names::new(&twice, &twice).place(0), None);
    }
}
