//! Two versions that wait for a decision: which they are, and what a decision says.
use aulora_api::{
    Id,
    files::{Conflict, Decision, File, FilePlace, Once, Person, Resolve, Side},
};

/// What was compared on the screen. A decision counts only for exactly these two.
#[derive(Clone, Debug, PartialEq)]
pub struct Compared {
    pub file: Id,
    pub conflict: Conflict,
    /// The current version at that moment.
    pub head: i64,
}

/// How the comparison stands after news of the file.
#[derive(Clone, Debug, PartialEq)]
pub enum Standing {
    Same,
    /// One side has moved on. Load these, and let the person look again before they decide.
    Moved(Compared),
    /// Somebody else has decided.
    Decided,
}

impl Compared {
    pub fn new(file: &File, conflict: Conflict) -> Self {
        Self {
            file: file.id.clone(),
            conflict,
            head: file.revision,
        }
    }

    /// The version on this side.
    pub fn revision(&self, side: Side) -> i64 {
        match side {
            Side::Current => self.head,
            Side::Other => self.conflict.tip,
        }
    }

    /// Where both come from.
    pub fn base(&self) -> i64 {
        self.conflict.base
    }

    /// `head` is the current version now, and `open` are all conflicts that are left, both
    /// from the snapshot of `file:<id>`.
    pub fn standing(&self, head: i64, open: &[Conflict]) -> Standing {
        let Some(now) = open.iter().find(|it| it.id == self.conflict.id) else {
            return Standing::Decided;
        };
        let now = Self {
            file: self.file.clone(),
            conflict: now.clone(),
            head,
        };
        if now == *self {
            Standing::Same
        } else {
            Standing::Moved(now)
        }
    }

    pub fn decide(&self, once: Once, decision: Decision) -> Resolve {
        Resolve {
            file: self.file.clone(),
            once,
            conflict: self.conflict.id,
            head: self.head,
            tip: self.conflict.tip,
            decision,
        }
    }

    /// `side` stays in the file, and the other one becomes the file `new` beside it, for the
    /// same people.
    pub fn keep_both(&self, side: Side, new: Id, name: String, file: &File) -> Decision {
        Decision::KeepBoth {
            side,
            file: new,
            name,
            place: file.place.clone(),
            seen: file.people.clone(),
            people: match file.place {
                // In a channel, sharing by name says less than the channel itself.
                FilePlace::Channel(_) => Vec::new(),
                FilePlace::Private => file.people.clone(),
            },
        }
    }
}

/// `Plan (Mira).docx`, for the file that "keep both" makes. `mark` is whose version it is, or
/// where it comes from.
pub fn name_beside(name: &str, mark: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, ending)) if !stem.is_empty() => format!("{stem} ({mark}).{ending}"),
        _ => format!("{name} ({mark})"),
    }
}

/// Everybody who would read the new file by name. For a client that says so first.
pub fn readers(decision: &Decision) -> &[Person] {
    match decision {
        Decision::KeepBoth { people, .. } => people,
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rights::file;

    fn conflict(id: i64, tip: i64) -> Conflict {
        Conflict {
            id,
            base: 1,
            tip,
            from_drive: false,
        }
    }

    fn compared() -> Compared {
        let mut file = file("f");
        file.revision = 5;
        Compared::new(&file, conflict(1, 4))
    }

    #[test]
    fn a_decision_names_both_versions_that_were_seen() {
        let compared = compared();
        let once = Once {
            save: Id::new("s").unwrap(),
            epoch: 9,
        };
        let keep = Decision::Keep { side: Side::Other };
        let made = compared.decide(once, keep);
        assert_eq!((made.conflict, made.head, made.tip), (1, 5, 4));
        let sides = [Side::Current, Side::Other].map(|side| compared.revision(side));
        assert_eq!((sides, compared.base()), ([5, 4], 1));
    }

    #[test]
    fn a_side_that_moved_on_is_looked_at_again() {
        let seen = compared();
        assert_eq!(
            seen.standing(5, &[conflict(2, 3), conflict(1, 4)]),
            Standing::Same
        );
        let Standing::Moved(now) = seen.standing(6, &[conflict(1, 4)]) else {
            panic!("the current version is another one");
        };
        assert_eq!((now.head, now.conflict.tip), (6, 4));
        let other = seen.standing(5, &[conflict(1, 7)]);
        assert!(matches!(other, Standing::Moved(now) if now.conflict.tip == 7));
        assert_eq!(seen.standing(5, &[conflict(2, 3)]), Standing::Decided);
    }

    #[test]
    fn both_are_kept_for_the_same_people() {
        let mut file = file("f");
        file.people = vec![Person {
            user: Id::new("theo").unwrap(),
            edit: true,
        }];
        let new = || Id::new("n").unwrap();
        let seen = compared();
        let made = seen.keep_both(Side::Current, new(), "x".into(), &file);
        assert_eq!(readers(&made), file.people);
        // The server compares it with who has the file by then.
        let had = |made: &Decision| matches!(made, Decision::KeepBoth { seen, .. } if *seen == file.people);
        assert!(had(&made));
        file.place = FilePlace::Channel(Id::new("c").unwrap());
        let made = seen.keep_both(Side::Current, new(), "x".into(), &file);
        assert!(readers(&made).is_empty());
    }

    #[test]
    fn the_second_name_keeps_the_ending() {
        assert_eq!(name_beside("Plan.v2.docx", "Mira"), "Plan.v2 (Mira).docx");
        assert_eq!(name_beside("README", "Drive"), "README (Drive)");
        assert_eq!(name_beside(".env", "Mira"), ".env (Mira)");
    }
}
