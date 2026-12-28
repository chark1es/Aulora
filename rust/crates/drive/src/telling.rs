//! Pictures say where they were taken. Drive keeps them as they are, so before others can read
//! one, the person is asked, but only if it really says something.

use aulora_api::{
    Id,
    files::{File, FilePlace, Person},
};
use aulora_client_clean::{Doing, Kind, Question, REMOVE, Tells, question};

/// What looking at one file came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finding {
    /// It says nothing, or it is no picture.
    Nothing,
    Tells(Kind, Tells),
    /// Nobody can say what is in it, so it can't be taken out either.
    Unsure,
}

/// What becomes of a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Take {
    AsItIs,
    /// Without the place and the camera.
    Clean,
    Leave,
}

/// A question with two answers. Nothing is chosen beforehand.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    /// The file that it is about, if it is only one of several.
    pub name: Option<String>,
    pub text: String,
    pub answers: [(Take, &'static str); 2],
}

/// Files that somebody is about to let others read, until every question is answered.
#[derive(Clone, Debug)]
pub struct Telling {
    doing: Doing,
    /// Each with its name, and with what becomes of it once that is known.
    files: Vec<(String, Finding, Option<Take>)>,
}

impl Telling {
    pub fn new(files: Vec<(String, Finding)>, doing: Doing) -> Self {
        let known = |(name, finding)| {
            let nothing = match finding {
                Finding::Nothing => true,
                // Something like a comment.
                Finding::Tells(_, tells) => !tells.anything(),
                Finding::Unsure => false,
            };
            (name, finding, nothing.then_some(Take::AsItIs))
        };
        Self {
            doing,
            files: files.into_iter().map(known).collect(),
        }
    }

    /// One question for all that can be cleaned, and then one for each that can't.
    pub fn ask(&self) -> Option<Ask> {
        if let Some((asked, name)) = self.together() {
            return Some(Ask {
                name,
                text: asked.text,
                answers: [(Take::Clean, asked.clean), (Take::AsItIs, asked.as_it_is)],
            });
        }
        let (name, ..) = self.files.iter().find(|(_, _, take)| take.is_none())?;
        Some(Ask {
            name: (self.files.len() > 1).then(|| name.clone()),
            text: self.doing.warning(),
            answers: [(Take::AsItIs, self.doing.as_it_is()), (Take::Leave, REMOVE)],
        })
    }

    /// With the name of the file if the words are only about one of several.
    fn together(&self) -> Option<(Question, Option<String>)> {
        let waits = |(_, finding, take): &(String, Finding, Option<Take>)| {
            take.is_none() && matches!(finding, Finding::Tells(..))
        };
        if !self.files.iter().any(waits) {
            return None;
        }
        let sure = |(_, finding, _): &&(String, Finding, Option<Take>)| *finding != Finding::Unsure;
        let named: Vec<_> = self.files.iter().filter(sure).collect();
        let all: Vec<_> = named
            .iter()
            .map(|(_, finding, _)| match finding {
                Finding::Tells(kind, tells) => (*kind, *tells),
                // It is only counted. The kind matters for a file that is alone.
                Finding::Nothing | Finding::Unsure => (Kind::Jpeg, Tells::default()),
            })
            .collect();
        let name = match named[..] {
            [(name, ..)] if self.files.len() > 1 => Some(name.clone()),
            _ => None,
        };
        Some((question(&all, self.doing)?, name))
    }

    /// The answer to [`ask`](Self::ask). One that it didn't offer changes nothing.
    pub fn answer(&mut self, take: Take) {
        let together = self.together().is_some();
        let mut open = self.files.iter_mut().filter(|(_, _, take)| take.is_none());
        match (together, take) {
            (true, Take::Clean | Take::AsItIs) => {
                for (_, finding, own) in open {
                    if matches!(finding, Finding::Tells(..)) {
                        *own = Some(take);
                    }
                }
            }
            (false, Take::AsItIs | Take::Leave) => {
                if let Some((_, _, own)) = open.next() {
                    *own = Some(take);
                }
            }
            _ => {}
        }
    }

    /// What becomes of each file, in their order. Nothing until every question is answered, and
    /// until then no byte of any of them may leave.
    pub fn takes(&self) -> Option<Vec<Take>> {
        self.files.iter().map(|(_, _, take)| *take).collect()
    }
}

/// Whether anybody but `me` can read what is there.
pub fn others_read(place: &FilePlace, people: &[Person], me: &Id) -> bool {
    matches!(place, FilePlace::Channel(_)) || people.iter().any(|person| person.user != *me)
}

/// The same for a file that is there already. If somebody else owns it, that is one.
pub(crate) fn others_read_file(file: &File, me: &Id) -> bool {
    file.owner != *me || others_read(&file.place, &file.people, me)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLACE: Finding = Finding::Tells(
        Kind::Jpeg,
        Tells {
            place: true,
            camera: true,
        },
    );

    fn telling(files: &[Finding]) -> Telling {
        let named = files.iter().enumerate();
        let named = named.map(|(at, finding)| (format!("{at}.jpg"), *finding));
        Telling::new(named.collect(), Doing::Add)
    }

    #[test]
    fn nobody_is_asked_about_files_that_say_nothing() {
        let comment = Finding::Tells(Kind::Png, Tells::default());
        let files = telling(&[Finding::Nothing, comment]);
        assert_eq!(files.ask(), None);
        assert_eq!(files.takes(), Some(vec![Take::AsItIs; 2]));
        assert_eq!(telling(&[]).takes(), Some(vec![]));
    }

    #[test]
    fn several_files_are_one_question() {
        let mut files = telling(&[PLACE, Finding::Nothing, PLACE]);
        let ask = files.ask().unwrap();
        assert_eq!(ask.name, None);
        assert!(ask.text.starts_with("2 of these files say where"));
        let answers = [
            (Take::Clean, "Add without the place"),
            (Take::AsItIs, "Add as it is"),
        ];
        assert_eq!(ask.answers, answers);
        // Nothing goes before the answer, not even the file that says nothing.
        assert_eq!(files.takes(), None);
        // This isn't one of the answers.
        files.answer(Take::Leave);
        assert_eq!(files.takes(), None);
        files.answer(Take::Clean);
        assert_eq!(files.ask(), None);
        let takes = vec![Take::Clean, Take::AsItIs, Take::Clean];
        assert_eq!(files.takes(), Some(takes));
    }

    #[test]
    fn each_file_that_cannot_be_cleaned_is_a_question_of_its_own() {
        let mut files = telling(&[Finding::Unsure, PLACE, Finding::Unsure]);
        // The others first, and they are the only ones that it speaks of.
        let ask = files.ask().unwrap();
        assert!(ask.text.starts_with("This picture says where"), "{ask:?}");
        assert_eq!(ask.name.as_deref(), Some("1.jpg"));
        files.answer(Take::AsItIs);
        let ask = files.ask().unwrap();
        assert_eq!(ask.name.as_deref(), Some("0.jpg"));
        assert_eq!(ask.text, Doing::Add.warning());
        // It can't be cleaned, so nobody may believe that it was.
        files.answer(Take::Clean);
        assert_eq!(files.ask(), Some(ask));
        files.answer(Take::Leave);
        let ask = files.ask().unwrap();
        assert_eq!(ask.name.as_deref(), Some("2.jpg"));
        assert_eq!(files.takes(), None);
        files.answer(Take::AsItIs);
        let takes = vec![Take::Leave, Take::AsItIs, Take::AsItIs];
        assert_eq!(files.takes(), Some(takes));
    }

    #[test]
    fn only_ones_own_place_is_read_by_nobody_else() {
        let id = |text| Id::new(text).unwrap();
        let (me, person) = (id("mira"), |text| Person {
            user: id(text),
            edit: false,
        });
        let private = FilePlace::Private;
        assert!(!others_read(&private, &[], &me));
        assert!(!others_read(&private, &[person("mira")], &me));
        assert!(others_read(&private, &[person("theo")], &me));
        assert!(others_read(&FilePlace::Channel(id("open")), &[], &me));
    }
}
