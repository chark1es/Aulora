//! Files in messages, as words and shapes: those that are there, and those that somebody
//! adds. Nothing here loads or sends one.

use aulora_api::{Id, attachments::Attachment, chat::MAX_ATTACHMENTS};
use aulora_client_files::{pages::Column, upload::State};

const NAMELESS: &str = "File without a name";
/// Longer names are shortened in their middle. File systems take 255 bytes.
const LONGEST_NAME: usize = 120;
/// No side of a picture is longer than that. Whoever says so is wrong.
const LONGEST_SIDE: u32 = 100_000;

/// What an app can do with a file, beyond saving it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// It can be shown. If the phone can't read it after all, it can still be saved.
    Picture,
    Pdf,
    Video,
    Sound,
    Other,
}

impl Kind {
    /// By what the server found in the bytes, and never by the name.
    fn of(mime: Option<&str>) -> Self {
        match mime.unwrap_or_default() {
            "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/avif"
            | "image/heic" | "image/heif" => Self::Picture,
            "application/pdf" => Self::Pdf,
            mime if mime.starts_with("video/") => Self::Video,
            mime if mime.starts_with("audio/") => Self::Sound,
            _ => Self::Other,
        }
    }

    fn word(self) -> &'static str {
        match self {
            Self::Picture => "Picture",
            Self::Pdf => "PDF",
            Self::Video => "Video",
            Self::Sound => "Sound",
            Self::Other => "File",
        }
    }
}

/// What is known about a file of a message.
#[derive(Clone, Copy, Debug)]
pub enum Known<'a> {
    /// The server hasn't answered yet.
    Asked,
    There(&'a Attachment),
    /// It was deleted, or this person may not see it.
    Gone,
}

/// One file of a message, as a row shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    pub id: Id,
    /// Nothing while there is nothing to open or save.
    pub kind: Option<Kind>,
    pub name: String,
    /// What it is, and how large.
    pub detail: String,
    /// Width and height of a picture, so that its row is as high before it is there.
    pub shape: Option<(u32, u32)>,
    /// Stands in for a picture until it is there.
    pub blurhash: Option<String>,
}

impl File {
    pub fn new(id: &Id, known: Known<'_>) -> Self {
        let empty = |name: &str| Self {
            id: id.clone(),
            kind: None,
            name: name.into(),
            detail: String::new(),
            shape: None,
            blurhash: None,
        };
        let file = match known {
            Known::Asked => return empty("Loading a file…"),
            Known::Gone => return empty("This file isn’t here any more."),
            Known::There(file) => file,
        };
        let kind = Kind::of(file.mime.as_deref());
        let is_picture = kind == Kind::Picture;
        Self {
            kind: Some(kind),
            name: clean(file.name.as_deref().unwrap_or_default()),
            detail: format!("{}, {}", kind.word(), size(file.size)),
            shape: file.dimensions.as_deref().and_then(shape),
            blurhash: file.blurhash.clone().filter(|_| is_picture),
            ..empty("")
        }
    }

    /// What a screen reader says for it.
    pub fn spoken(&self) -> String {
        if self.detail.is_empty() {
            self.name.clone()
        } else {
            format!("{}, {}", self.name, self.detail)
        }
    }
}

/// The name of a file that somebody else chose, to be shown and to save it under. It is
/// one name and no path, isn't hidden, and shows its true ending on one line.
pub fn clean(name: &str) -> String {
    let harmful = |letter: char| {
        (letter.is_control() && !letter.is_whitespace())
            || matches!(letter, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            // These turn the direction of what follows, so that another ending is seen.
            || matches!(letter, '\u{61c}' | '\u{200e}' | '\u{200f}')
            || matches!(letter, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            // Nobody sees these, and many of them push the ending out of sight.
            || matches!(letter, '\u{200b}' | '\u{2060}' | '\u{feff}')
            || matches!(letter, '\u{2800}' | '\u{3164}' | '\u{ffa0}')
    };
    let name: String = name.chars().filter(|letter| !harmful(*letter)).collect();
    // The same goes for spaces and new lines.
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let name = name.trim_matches(|letter: char| letter == '.' || letter.is_whitespace());
    if name.is_empty() {
        return NAMELESS.into();
    }
    if name.len() <= LONGEST_NAME {
        return name.into();
    }
    // The ending says what it is, so it stays.
    let ending = name.rfind('.').map_or("", |at| &name[at..]);
    let ending = if ending.len() <= 16 { ending } else { "" };
    let mut end = LONGEST_NAME - ending.len() - '…'.len_utf8();
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…{ending}", &name[..end])
}

/// A size as both phones write it, in steps of a thousand.
pub fn size(bytes: u64) -> String {
    match bytes {
        1 => return "1 byte".into(),
        0..1000 => return format!("{bytes} bytes"),
        _ => {}
    }
    let mut unit = 1000;
    for name in ["kB", "MB", "GB"] {
        let whole = bytes.saturating_add(unit / 2) / unit;
        if whole < 1000 || name == "GB" {
            let tenths = bytes.saturating_mul(10).saturating_add(unit / 2) / unit;
            return if tenths < 100 && tenths % 10 != 0 {
                format!("{}.{} {name}", tenths / 10, tenths % 10)
            } else {
                format!("{whole} {name}")
            };
        }
        unit *= 1000;
    }
    unreachable!("the last unit takes everything")
}

/// Reads `1280x720`. The uploader measured it, so it can be anything.
fn shape(text: &str) -> Option<(u32, u32)> {
    let (width, height) = text.split_once('x')?;
    let side = |text: &str| {
        let side = text.parse().ok()?;
        (1..=LONGEST_SIDE).contains(&side).then_some(side)
    };
    Some((side(width)?, side(height)?))
}

/// How large a picture is drawn in a row that is `width` wide, and at most `highest` high.
/// A small one isn't made larger, and a very long one keeps a side that a finger can hit.
pub fn fit((wide, high): (u32, u32), width: f32, highest: f32, least: f32) -> (f32, f32) {
    let (wide, high) = (wide as f32, high as f32);
    let scale = (width / wide).min(highest / high).min(1.);
    let side = |length: f32, most: f32| (length * scale).max(least).min(most);
    (side(wide, width), side(high, highest))
}

/// Which of the files that somebody picked go into a message, and what to say about the
/// others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Taken {
    /// The places of those that go in.
    pub files: Vec<usize>,
    pub problem: Option<String>,
}

/// `there` files are in the message already. `picked` are names and sizes, and `most` is the
/// largest size that the server takes. What isn't known yet goes in, and has to be asked
/// about again once it is. The server decides in the end.
pub fn take(there: usize, picked: &[(String, Option<u64>)], most: Option<u64>) -> Taken {
    let is_large = |size: Option<u64>| size.zip(most).is_some_and(|(size, most)| size > most);
    let (large, mut files): (Vec<usize>, Vec<usize>) =
        (0..picked.len()).partition(|at| is_large(picked[*at].1));
    let room = MAX_ATTACHMENTS.saturating_sub(there);
    let is_full = files.len() > room;
    files.truncate(room);
    let mut problems = vec![];
    if let (Some(first), Some(most)) = (large.first(), most) {
        let what = match large.len() {
            1 => format!("“{}” is too large.", clean(&picked[*first].0)),
            count => format!("{count} files are too large."),
        };
        problems.push(format!("{what} This server takes up to {}.", size(most)));
    }
    if is_full {
        problems.push(format!("A message takes up to {MAX_ATTACHMENTS} files."));
    }
    Taken {
        files,
        problem: (!problems.is_empty()).then(|| problems.join(" ")),
    }
}

/// How far a file is that goes into a message.
#[derive(Clone, Copy, Debug)]
pub enum Stage<'a> {
    /// The app fetches it from another app or a cloud, or makes it smaller.
    Preparing {
        /// In bytes, once it is known.
        size: Option<u64>,
        /// In hundredths, if whoever has it says so.
        done: Option<u8>,
    },
    /// The phone couldn't read it, or not any more.
    Unreadable,
    /// It is somewhere else, and there was no way to fetch it. Another try can work.
    Unreachable,
    Sending {
        state: &'a State,
        /// How many bytes the server has, and of how many.
        sent: (u64, u64),
    },
}

/// A file that is on its way into a message, above the field. Each can be taken out again,
/// whatever its stage is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Going {
    pub name: String,
    pub detail: String,
    /// In hundredths, while it is under way.
    pub done: Option<u8>,
    /// It doesn't get there without this person.
    pub is_stuck: bool,
}

impl Going {
    pub fn new(name: &str, stage: Stage<'_>) -> Self {
        let (detail, done, is_stuck) = match stage {
            Stage::Preparing { size: all, done } => {
                let done = done.map(|done| done.min(99));
                let share = done.map(|done| format!("{done}%"));
                let words = match (share, all.map(size)) {
                    (Some(share), Some(all)) => format!("Preparing, {share} of {all}"),
                    (Some(one), None) | (None, Some(one)) => format!("Preparing, {one}"),
                    (None, None) => "Preparing".into(),
                };
                (words, done, false)
            }
            Stage::Unreadable => ("This phone can’t read the file".into(), None, true),
            Stage::Unreachable => {
                let why = "It couldn’t be loaded. Check your connection, then add it again";
                (why.into(), None, true)
            }
            Stage::Sending { state, sent } => sending(state, sent),
        };
        Self {
            name: clean(name),
            detail,
            done,
            is_stuck,
        }
    }

    /// What a screen reader says for it.
    pub fn spoken(&self) -> String {
        format!("{}, {}", self.name, self.detail)
    }
}

fn sending(state: &State, (have, all): (u64, u64)) -> (String, Option<u8>, bool) {
    // Only the server's answer makes it complete.
    let share = u128::from(have) * 100 / u128::from(all.max(1));
    let share = share.min(99) as u8;
    let of = |words: &str| format!("{words}, {share}% of {}", size(all));
    match state {
        State::Running => (of("Sending"), Some(share), false),
        State::Waiting(_) => (of("Trying again soon"), Some(share), false),
        State::Paused => (of("Paused"), Some(share), false),
        State::SignIn => ("Sign in to go on".into(), Some(share), true),
        State::Done => (size(all), None, false),
        State::Gone => ("It has to be sent again".into(), None, true),
        State::Refused(why) => (why.clone(), None, true),
    }
}

/// One page of a PDF that the server draws, as a row of a list. It is the same for a file
/// of the Files area and for one in a message: [`Column`] knows whose pages they are, how
/// high each is, and where its picture comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    /// For a screen reader, and beside the list while it moves.
    pub label: String,
    /// It stands where the picture would be.
    pub problem: Option<&'static str>,
}

impl Page {
    /// `at` counts from zero.
    pub fn new(column: &Column, at: usize) -> Option<Self> {
        let count = column.len();
        (at < count).then(|| Self {
            label: format!("Page {} of {count}", at + 1),
            problem: (!column.readable(at)).then_some("This page can’t be shown."),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aulora_api::files::Pages;

    fn id() -> Id {
        Id::new("a1").unwrap()
    }

    fn attachment(name: &str, mime: &str) -> Attachment {
        Attachment {
            id: id(),
            uploader: Id::new("u1").unwrap(),
            size: 2_400_000,
            name: Some(name.into()),
            mime: Some(mime.into()),
            dimensions: Some("1280x720".into()),
            blurhash: Some("hash".into()),
            created_at: 0,
            url: String::new(),
            thumbnail_url: None,
        }
    }

    #[test]
    fn a_file_says_what_it_is_by_its_bytes_and_not_by_its_name() {
        let picture = attachment("Lake.png", "image/png");
        let file = File::new(&id(), Known::There(&picture));
        assert_eq!(file.kind, Some(Kind::Picture));
        assert_eq!(file.shape, Some((1280, 720)));
        assert_eq!(file.spoken(), "Lake.png, Picture, 2.4 MB");
        let photo = attachment("Lake.heic", "image/heic");
        let file = File::new(&id(), Known::There(&photo));
        assert_eq!(file.kind, Some(Kind::Picture));
        let program = attachment("Lake.png", "application/octet-stream");
        let file = File::new(&id(), Known::There(&program));
        assert_eq!((file.kind, file.blurhash), (Some(Kind::Other), None));
    }

    #[test]
    fn a_file_that_is_not_there_can_not_be_opened() {
        for known in [Known::Asked, Known::Gone] {
            let file = File::new(&id(), known);
            assert_eq!(file.kind, None);
            assert_eq!(file.spoken(), file.name);
        }
    }

    #[test]
    fn a_name_is_never_a_path_and_shows_its_true_ending() {
        let names = [
            ("../../etc/passwd", "etcpasswd"),
            (".hidden", "hidden"),
            ("bill\u{202e}fdp.exe", "billfdp.exe"),
            ("a\nb\u{2028}c.txt", "a b c.txt"),
            ("photo.jpg \u{2800}  \u{3000} .exe", "photo.jpg .exe"),
            ("Größe 😀.txt", "Größe 😀.txt"),
            ("..", NAMELESS),
            ("", NAMELESS),
        ];
        for (name, cleaned) in names {
            assert_eq!(clean(name), cleaned, "{name:?}");
        }
        let long = clean(&format!("{}.pdf", "ä".repeat(200)));
        assert!(
            long.len() <= LONGEST_NAME && long.ends_with("….pdf"),
            "{long}"
        );
        let odd = clean(&"ä.".repeat(200));
        assert!(odd.len() <= LONGEST_NAME, "{odd}");
    }

    #[test]
    fn sizes_are_short() {
        let sizes = [
            (0, "0 bytes"),
            (1, "1 byte"),
            (999, "999 bytes"),
            (1000, "1 kB"),
            (1449, "1.4 kB"),
            (999_499, "999 kB"),
            (999_500, "1 MB"),
            (25_000_000, "25 MB"),
            (3_200_000_000, "3.2 GB"),
        ];
        for (bytes, text) in sizes {
            assert_eq!(size(bytes), text);
        }
        assert!(size(u64::MAX).ends_with(" GB"));
    }

    #[test]
    fn only_a_shape_that_can_be_true_is_used() {
        assert_eq!(shape("3x2"), Some((3, 2)));
        for wrong in ["", "3", "0x5", "-1x5", "3x2x1", "999999999x1"] {
            assert_eq!(shape(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_picture_fits_and_a_finger_can_hit_it() {
        assert_eq!(fit((600, 300), 300., 400., 48.), (300., 150.));
        assert_eq!(fit((300, 800), 300., 400., 48.), (150., 400.));
        assert_eq!(fit((100, 100), 300., 400., 48.), (100., 100.));
        assert_eq!(fit((100_000, 1), 300., 400., 48.), (300., 48.));
    }

    #[test]
    fn what_does_not_fit_is_said_and_the_rest_goes_in() {
        let file = |name: &str, size| (name.to_owned(), size);
        let picked = [
            file("a", None),
            file("film.mp4", Some(50)),
            file("b", Some(5)),
        ];
        let taken = take(0, &picked, Some(10));
        assert_eq!(taken.files, [0, 2]);
        let problem = "“film.mp4” is too large. This server takes up to 10 bytes.";
        assert_eq!(taken.problem.as_deref(), Some(problem));
        let taken = take(MAX_ATTACHMENTS - 1, &picked, None);
        assert_eq!(taken.files, [0]);
        let problem = "A message takes up to 10 files.";
        assert_eq!(taken.problem.as_deref(), Some(problem));
        assert_eq!(take(0, &picked, None).problem, None);
    }

    #[test]
    fn a_file_on_its_way_is_complete_only_when_the_server_says_so() {
        let going = |state: State, have| {
            let sent = (have, 2_000_000);
            Going::new(
                "a.pdf",
                Stage::Sending {
                    state: &state,
                    sent,
                },
            )
        };
        let half = going(State::Running, 1_000_000);
        assert_eq!(half.spoken(), "a.pdf, Sending, 50% of 2 MB");
        assert_eq!(going(State::Running, 2_000_000).done, Some(99));
        assert_eq!(going(State::Done, 2_000_000).done, None);
        assert!(going(State::Gone, 0).is_stuck);
        assert!(!going(State::Waiting(5), 0).is_stuck);
        let refused = going(State::Refused("The server is full.".into()), 0);
        assert_eq!(refused.detail, "The server is full.");
    }

    #[test]
    fn a_file_can_be_prepared_before_its_size_is_known() {
        let going = |stage| Going::new("a.pdf", stage);
        let preparing = |size, done| going(Stage::Preparing { size, done });
        let early = preparing(None, None);
        assert_eq!(early.spoken(), "a.pdf, Preparing");
        assert!(!early.is_stuck);
        assert_eq!(preparing(Some(2000), None).detail, "Preparing, 2 kB");
        assert_eq!(preparing(None, Some(40)).detail, "Preparing, 40%");
        // It still has to be sent after that, so it is never complete here.
        let fetched = preparing(Some(2000), Some(100));
        assert_eq!(fetched.detail, "Preparing, 99% of 2 kB");
        assert_eq!(fetched.done, Some(99));
        assert!(going(Stage::Unreadable).is_stuck && going(Stage::Unreachable).is_stuck);
    }

    #[test]
    fn a_page_that_can_not_be_read_says_so_in_its_place() {
        let pages = Pages {
            sizes: vec![(10., 10.), (0., 0.)],
            url: "/v2/files/content/t".into(),
        };
        let column = Column::new(id(), 1, pages, 0);
        let page = |at| Page::new(&column, at);
        assert_eq!(page(0).unwrap().label, "Page 1 of 2");
        assert_eq!(page(0).unwrap().problem, None);
        assert!(page(1).unwrap().problem.is_some());
        assert_eq!(page(2), None);
    }
}
