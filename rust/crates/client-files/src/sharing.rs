//! Before others can read a file that is here already: whether somebody has to be asked, and
//! what. The server looks at the file, see [`GetTells`](aulora_api::files::GetTells).
use aulora_api::files::{File, FilePlace, Finding, Format, Person, Told};
use aulora_client_clean::{Doing, Kind, Question, Tells, question};

const LEAVE: &str = "Don’t share it";
const UNSURE_BEFORE: &str = "Nobody can say for certain whether an older version of this file tells where it was \
                             taken. If you share it as it is, others can read its older versions too. A copy becomes \
                             a second file, and yours stays as it is.";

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

/// Whether the server says anything about files of this kind. A photo from a phone can be one that
/// nothing here shows, such as a HEIC, so it looks at every other file too.
pub fn is_looked_at(format: Format) -> bool {
    match format {
        Format::Png | Format::Jpeg | Format::Gif | Format::Webp => true,
        Format::Film | Format::Sound | Format::Other => true,
        Format::Docx | Format::Xlsx | Format::Pptx | Format::Pdf | Format::Text => false,
    }
}

/// Whether somebody could read this file at `place` and with `people` who can't read it now.
/// Someone who is named can see its channel already, and nobody knows that here, so they count.
pub fn opens(file: &File, place: &FilePlace, people: &[Person]) -> bool {
    let moves = matches!(place, FilePlace::Channel(_)) && *place != file.place;
    let has_it = |person: &Person| {
        person.user == file.owner || file.people.iter().any(|own| own.user == person.user)
    };
    moves || !people.iter().all(has_it)
}

/// What to ask before a file of this kind goes to others as it is. `None` if there is nothing to ask.
/// [`Take::Clean`] is [`CopyClean`](aulora_api::files::CopyClean): the file itself stays.
pub fn ask(told: &Told, format: Format) -> Option<Ask> {
    let (now, before) = (told.current, told.older);
    let as_it_is = Doing::Share.as_it_is();
    if now.unsure {
        // It can't be cleaned either.
        return Some(Ask {
            name: None,
            text: Doing::Share.warning(),
            answers: [(Take::AsItIs, as_it_is), (Take::Leave, LEAVE)],
        });
    }
    let about = |finding: Finding, doing| {
        let tells = Tells {
            place: finding.place,
            camera: finding.camera,
        };
        let kind = match format {
            Format::Film => Kind::Film,
            Format::Sound => Kind::Sound,
            // Which kind of picture makes no difference.
            _ => Kind::Jpeg,
        };
        question(&[(kind, tells)], doing)
    };
    let asked = if now.is_empty() {
        about(before, Doing::ShareOlder)
    } else {
        let all = Finding {
            place: now.place || before.place,
            camera: now.camera || before.camera,
            unsure: false,
        };
        about(all, Doing::Share)
    };
    let unsure = before.unsure.then(|| Question {
        text: UNSURE_BEFORE.into(),
        clean: "Share a copy without its past",
        as_it_is,
    });
    let asked = asked.or(unsure)?;
    Some(Ask {
        name: None,
        text: asked.text,
        answers: [(Take::Clean, asked.clean), (Take::AsItIs, asked.as_it_is)],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rights::file;
    use aulora_api::Id;

    const NOTHING: Finding = Finding {
        place: false,
        camera: false,
        unsure: false,
    };
    const PLACE: Finding = Finding {
        place: true,
        ..NOTHING
    };
    const CAMERA: Finding = Finding {
        camera: true,
        ..NOTHING
    };
    const UNSURE: Finding = Finding {
        unsure: true,
        ..NOTHING
    };

    fn asked(current: Finding, older: Finding) -> Option<(String, [Take; 2])> {
        let told = Told {
            revision: 1,
            versions: 1,
            current,
            older,
        };
        ask(&told, Format::Jpeg).map(|ask| (ask.text, ask.answers.map(|(take, _)| take)))
    }

    #[test]
    fn the_question_names_what_it_is_about() {
        let told = Told {
            revision: 1,
            versions: 1,
            current: PLACE,
            older: NOTHING,
        };
        for (format, beginning) in [
            (Format::Film, "This film says where it was taken."),
            (Format::Sound, "This recording says where it was made."),
            // Only a photo that nothing here shows says so.
            (Format::Other, "This picture says where it was taken."),
        ] {
            assert!(is_looked_at(format));
            let text = ask(&told, format).unwrap().text;
            assert!(text.starts_with(beginning), "{text}");
        }
        assert!(!is_looked_at(Format::Docx) && !is_looked_at(Format::Text));
    }

    #[test]
    fn a_picture_that_says_nothing_goes_without_a_question() {
        assert_eq!(asked(NOTHING, NOTHING), None);
    }

    #[test]
    fn older_versions_are_asked_about_too() {
        let both = [Take::Clean, Take::AsItIs];
        let (text, takes) = asked(PLACE, NOTHING).unwrap();
        assert!(text.starts_with("This picture says where"), "{text}");
        assert_eq!(takes, both);
        // The place is what matters, whichever version has it.
        let (text, _) = asked(CAMERA, PLACE).unwrap();
        assert!(text.starts_with("This picture says where"), "{text}");
        // Somebody has cropped it here, and its first version still says it.
        let (text, takes) = asked(NOTHING, PLACE).unwrap();
        assert!(
            text.starts_with("An older version of this picture"),
            "{text}"
        );
        assert_eq!(takes, both);
        // This doesn't claim that one says it.
        assert_eq!(asked(NOTHING, UNSURE), Some((UNSURE_BEFORE.into(), both)));
    }

    #[test]
    fn nobody_is_offered_a_clean_copy_of_what_cannot_be_cleaned() {
        for (now, before) in [(UNSURE, NOTHING), (UNSURE, PLACE)] {
            let (text, takes) = asked(now, before).unwrap();
            assert_eq!(text, Doing::Share.warning());
            assert_eq!(takes, [Take::AsItIs, Take::Leave]);
        }
    }

    #[test]
    fn only_new_readers_count() {
        let id = |text: &str| Id::new(text).unwrap();
        let person = |name: &str, edit| Person {
            user: id(name),
            edit,
        };
        let mut own = file("a");
        own.people = vec![person("theo", false)];
        let (private, open) = (FilePlace::Private, FilePlace::Channel(id("open")));
        let owner = Person {
            user: own.owner.clone(),
            edit: true,
        };
        assert!(!opens(&own, &private, &[]));
        // Theo reads it already, also if they may change it from now on.
        assert!(!opens(&own, &private, &[person("theo", true), owner]));
        assert!(opens(&own, &private, &[person("vera", false)]));
        assert!(opens(&own, &open, &own.people));
        own.place = open.clone();
        assert!(!opens(&own, &open, &own.people));
        assert!(!opens(&own, &private, &own.people));
        assert!(opens(&own, &FilePlace::Channel(id("other")), &own.people));
    }
}
