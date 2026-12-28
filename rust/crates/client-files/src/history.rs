//! The versions of a file. They come oldest first, and people read them latest first.
use crate::rights::{Allowed, Refusal, Rights};
use aulora_api::{
    Id,
    files::{History, Version},
};

#[derive(Clone, Debug)]
pub struct Versions {
    file: Id,
    /// Oldest first.
    all: Vec<Version>,
    complete: bool,
}

impl Versions {
    pub fn new(file: Id) -> Self {
        Self {
            file,
            all: Vec::new(),
            complete: false,
        }
    }

    /// The versions after those that are there, until there are no more.
    pub fn next(&self) -> Option<History> {
        (!self.complete).then(|| History {
            file: self.file.clone(),
            after: self.all.last().map_or(0, |last| last.revision),
        })
    }

    pub fn take(&mut self, answer: Vec<Version>) {
        let last = self.all.last().map_or(0, |last| last.revision);
        let new = answer.into_iter().filter(|version| version.revision > last);
        let before = self.all.len();
        self.all.extend(new);
        self.complete = self.all.len() == before;
    }

    /// The stream says that there is another version, or that something else about them has
    /// changed, such as after a decision.
    pub fn changed(&mut self) {
        self.complete = false;
    }

    /// Retention or a restore can take content away from versions that are here already. Reads
    /// all of them again, as when the history is opened.
    pub fn again(&mut self) {
        self.all.clear();
        self.complete = false;
    }

    pub fn latest_first(&self) -> impl ExactSizeIterator<Item = &Version> {
        self.all.iter().rev()
    }

    pub fn get(&self, revision: i64) -> Option<&Version> {
        let at = self.all.binary_search_by_key(&revision, |it| it.revision);
        at.ok().map(|at| &self.all[at])
    }
}

/// Open a version, or save it to disk.
pub fn read(version: &Version, rights: Rights<'_>) -> Allowed {
    if rights.file.deleted_at.is_some() {
        return Err(Refusal::Deleted);
    }
    if version.lost {
        return Err(Refusal::Lost);
    }
    version.kept.then_some(()).ok_or(Refusal::Removed)
}

/// Make it the current one again.
pub fn restore(version: &Version, rights: Rights<'_>) -> Allowed {
    rights.save()?;
    if version.revision == rights.file.revision {
        return Err(Refusal::Current);
    }
    read(version, rights)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rights::file;

    fn version(revision: i64) -> Version {
        Version {
            revision,
            parents: Vec::new(),
            author: Id::new("mira").unwrap(),
            at: revision,
            size: 1,
            kept: true,
            lost: false,
        }
    }

    #[test]
    fn versions_are_fetched_to_the_end_and_shown_from_there() {
        let mut versions = Versions::new(Id::new("f").unwrap());
        assert_eq!(versions.next().unwrap().after, 0);
        versions.take(vec![version(3), version(8)]);
        assert_eq!(versions.next().unwrap().after, 8);
        // One that came twice is there once.
        versions.take(vec![version(8), version(9)]);
        versions.take(vec![]);
        assert!(versions.next().is_none());
        let shown: Vec<i64> = versions.latest_first().map(|it| it.revision).collect();
        assert_eq!(shown, [9, 8, 3]);
        assert_eq!((versions.get(8).is_some(), versions.get(4)), (true, None));
        versions.changed();
        assert_eq!(versions.next().unwrap().after, 9);
        versions.again();
        assert_eq!(versions.next().unwrap().after, 0);
    }

    #[test]
    fn a_version_says_why_it_cannot_be_opened_or_restored() {
        let mira = Id::new("mira").unwrap();
        let mut file = file("a");
        file.revision = 9;
        let mut old = version(3);
        let rights = Rights {
            file: &file,
            user: &mira,
        };
        assert_eq!(
            (read(&old, rights), restore(&old, rights)),
            (Ok(()), Ok(()))
        );
        assert_eq!(restore(&version(9), rights), Err(Refusal::Current));
        old.kept = false;
        assert_eq!(restore(&old, rights), Err(Refusal::Removed));
        old.lost = true;
        assert_eq!(read(&old, rights), Err(Refusal::Lost));
        // Over a current version that is lost, an old one is what puts it right.
        file.lost = true;
        let rights = Rights {
            file: &file,
            user: &mira,
        };
        assert_eq!(restore(&version(3), rights), Ok(()));
    }
}
