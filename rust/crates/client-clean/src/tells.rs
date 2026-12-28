//! What a file tells about the moment in which it was made, and how to ask people whether
//! others may know that. If something can't be read for sure, it counts as told.
use crate::{Kind, exif::Notes};

/// What [`Plan`](crate::Plan) takes out of a file. Both can be false: then it was only
/// something like a comment.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Tells {
    /// Where it was made.
    pub place: bool,
    /// When, with what device or by whom.
    pub camera: bool,
}

/// In small letters, as XMP, films and the notes of a PNG write them.
const PLACES: [&[u8]; 9] = [
    b"gps",
    b"latitude",
    b"longitude",
    b"location",
    b"iso6709",
    b":city",
    b":country",
    b"\xa9xyz",
    // A box of a film, with the four zeros that follow its name. `velocity` has it too.
    b"loci\0\0\0\0",
];
const CAMERAS: [&[u8]; 21] = [
    b"createdate",
    b"datecreated",
    b"datetime",
    b"creation",
    b"recorded",
    b"tiff:make",
    b"tiff:model",
    b".make",
    b".model",
    b"\xa9mak",
    b"\xa9mod",
    b"\xa9day",
    b"\xa9aut",
    b"camera",
    b"serial",
    b"device",
    b"lens",
    b"artist",
    b"author",
    b"dc:creator",
    b"owner",
];

const MAKER: u16 = 0x010f;
const MODEL: u16 = 0x0110;
const CHANGED: u16 = 0x0132;
const ARTIST: u16 = 0x013b;
const RIGHTS: u16 = 0x8298;
const MORE: u16 = 0x8769;
const WHERE: u16 = 0x8825;
/// In the second list: when it was taken, how long it was exposed, the camera's own notes,
/// its owner, numbers and lens.
const TAKEN: [u16; 9] = [
    0x9003, 0x9004, 0x829a, 0x927c, 0xa430, 0xa431, 0xa433, 0xa434, 0xa435,
];
const LATITUDE: u16 = 2;
const LONGITUDE: u16 = 4;

impl Tells {
    pub fn anything(self) -> bool {
        self.place || self.camera
    }

    pub(crate) fn unsure(&mut self) {
        *self = Self {
            place: true,
            camera: true,
        };
    }

    /// A text, or something with texts in it.
    pub(crate) fn words(&mut self, text: &[u8]) {
        let text = text.to_ascii_lowercase();
        let has = |word: &&[u8]| text.windows(word.len()).any(|part| part == *word);
        self.place = self.place || PLACES.iter().any(has);
        self.camera = self.camera || CAMERAS.iter().any(has);
    }

    /// The notes of a camera.
    pub(crate) fn exif(&mut self, notes: &[u8]) {
        if self.lists(notes).is_none() {
            self.unsure();
        }
    }

    /// `None` if a list can't be read to its end.
    fn lists(&mut self, notes: &[u8]) -> Option<()> {
        let notes = Notes::open(notes)?;
        let first = notes.tags(notes.first()?)?;
        let own = [MAKER, MODEL, CHANGED, ARTIST, RIGHTS];
        self.camera |= first.iter().any(|(tag, _)| own.contains(tag));
        for (tag, value) in first {
            match tag {
                MORE => {
                    let more = notes.tags(value)?;
                    self.camera |= more.iter().any(|(tag, _)| TAKEN.contains(tag));
                }
                // Many phones write this list also without a place, to say its version.
                WHERE => {
                    let list = notes.tags(value)?;
                    let place = |tag: u16| [LATITUDE, LONGITUDE].contains(&tag);
                    self.place |= list.iter().any(|(tag, _)| place(*tag));
                }
                _ => {}
            }
        }
        Some(())
    }

    /// What news agencies write, inside of what Photoshop adds to a JPEG.
    pub(crate) fn agency(&mut self, bytes: &[u8]) {
        for field in bytes.windows(3) {
            match field {
                // The place, the city, the region and the country.
                [0x1c, 2, 26 | 27 | 90 | 92 | 95 | 100 | 101] => self.place = true,
                // The day, the time, the author and the source.
                [0x1c, 2, 55 | 60 | 80 | 85 | 110 | 115 | 116] => self.camera = true,
                _ => {}
            }
        }
    }
}

/// What somebody is about to do with the files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Doing {
    /// Putting new files where others can read them.
    Add,
    /// Letting others read what is already there.
    Share,
}

impl Doing {
    /// The answer that changes nothing. It fits [`WARNING`](crate::WARNING) too.
    pub fn as_it_is(self) -> &'static str {
        match self {
            Self::Add => "Add as it is",
            Self::Share => "Share as it is",
        }
    }
}

/// What to ask once for some files, with its two answers. Nothing is chosen beforehand.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub text: String,
    pub clean: &'static str,
    pub as_it_is: &'static str,
}

/// `files` are all that somebody picked, except those that can't be cleaned: ask about each
/// of them by itself. `None` if no file tells anything.
pub fn question(files: &[(Kind, Tells)], doing: Doing) -> Option<Question> {
    let place = files.iter().any(|(_, tells)| tells.place);
    let telling = |tells: &Tells| {
        if place {
            tells.place
        } else {
            tells.camera
        }
    };
    let count = files.iter().filter(|(_, tells)| telling(tells)).count();
    if count == 0 {
        return None;
    }
    let says = match files {
        [(kind, _)] => {
            let (what, made) = match kind {
                Kind::Film => ("film", "taken"),
                Kind::Sound => ("recording", "made"),
                _ => ("picture", "taken"),
            };
            let told = if place { "where" } else { "when and with what" };
            format!("This {what} says {told} it was {made}.")
        }
        _ => {
            let told = if place { "where" } else { "when and with what" };
            let who = if count == files.len() {
                format!("These {count} files say {told} they were")
            } else if count == 1 {
                format!("One of these files says {told} it was")
            } else {
                format!("{count} of these files say {told} they were")
            };
            format!("{who} taken or made.")
        }
    };
    Some(Question {
        text: format!("{says} Others will be able to see that."),
        clean: match (doing, place) {
            (Doing::Add, true) => "Add without the place",
            (Doing::Add, false) => "Add without this data",
            (Doing::Share, true) => "Share a copy without the place",
            (Doing::Share, false) => "Share a copy without this data",
        },
        as_it_is: doing.as_it_is(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTHING: Tells = Tells {
        place: false,
        camera: false,
    };
    const CAMERA: Tells = Tells {
        place: false,
        camera: true,
    };
    const PLACE: Tells = Tells {
        place: true,
        camera: true,
    };

    fn text(files: &[(Kind, Tells)]) -> String {
        question(files, Doing::Add).unwrap().text
    }

    #[test]
    fn the_question_fits_the_files() {
        let end = "Others will be able to see that.";
        for (files, wanted) in [
            (
                &[(Kind::Heif, PLACE)][..],
                "This picture says where it was taken.",
            ),
            (&[(Kind::Film, PLACE)], "This film says where it was taken."),
            (
                &[(Kind::Sound, PLACE)],
                "This recording says where it was made.",
            ),
            (
                &[(Kind::Jpeg, CAMERA)],
                "This picture says when and with what it was taken.",
            ),
            (
                &[(Kind::Jpeg, PLACE), (Kind::Png, CAMERA)],
                "One of these files says where it was taken or made.",
            ),
            (
                &[
                    (Kind::Jpeg, PLACE),
                    (Kind::Film, PLACE),
                    (Kind::Png, NOTHING),
                ],
                "2 of these files say where they were taken or made.",
            ),
            (
                &[(Kind::Jpeg, CAMERA), (Kind::Film, CAMERA)],
                "These 2 files say when and with what they were taken or made.",
            ),
        ] {
            assert_eq!(text(files), format!("{wanted} {end}"));
        }
        for files in [&[][..], &[(Kind::Jpeg, NOTHING)]] {
            assert_eq!(question(files, Doing::Share), None);
        }
    }

    #[test]
    fn the_answers_fit_what_somebody_does() {
        let answers = |tells, doing| {
            let asked = question(&[(Kind::Jpeg, tells)], doing).unwrap();
            (asked.clean, asked.as_it_is)
        };
        let add = ("Add without the place", "Add as it is");
        assert_eq!(answers(PLACE, Doing::Add), add);
        let share = ("Share a copy without this data", "Share as it is");
        assert_eq!(answers(CAMERA, Doing::Share), share);
    }

    #[test]
    fn a_word_in_another_word_tells_nothing() {
        let mut tells = Tells::default();
        tells.words(b"hdrgm:HDRCapacityMax velocity opacity allocated");
        assert_eq!(tells, NOTHING);
        tells.words(b"<exif:GPSLatitude>");
        assert!(tells.place && !tells.camera);
    }

    #[test]
    fn notes_that_cannot_be_read_count_as_told() {
        for notes in [&b""[..], b"II*\0", b"MM\0*\0\0\0\x08\0\x05\x01\x12"] {
            let mut tells = Tells::default();
            tells.exif(notes);
            assert_eq!(tells, PLACE);
        }
    }
}
