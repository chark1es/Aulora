//! One question about all files that were picked together, before others can
//! open them. The words are in `aulora-client-clean`.
use crate::{Care, PICTURES, clean::Look, tray::Desk};
use aulora_client_clean::{Doing, Kind, Tells, question};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

/// What is asked, on screen until somebody has answered.
#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    pub number: u32,
    /// The files that wait for the answer.
    pub rows: Vec<u32>,
    pub text: String,
    pub clean: &'static str,
    pub as_it_is: &'static str,
}

/// Files that were picked together.
pub struct Batch {
    number: u32,
    /// How many haven't been looked at yet.
    left: Cell<usize>,
    seen: RefCell<Vec<Seen>>,
}

struct Seen {
    row: u32,
    kind: Kind,
    tells: Tells,
    /// It has something that can be taken out.
    waits: bool,
}

impl Batch {
    pub fn new(number: u32, files: usize) -> Rc<Self> {
        Rc::new(Self {
            number,
            left: Cell::new(files),
            seen: RefCell::new(vec![]),
        })
    }

    /// Hears about each file once, also if it couldn't be read. The last one
    /// brings up the question, or lets all of them go on if there is none.
    pub fn looked(&self, desk: Desk, row: u32, look: Option<&Look>) {
        let seen = match look {
            Some(Look::Nothing) => Some((Kind::Rare, Tells::default(), false)),
            Some(Look::Cleaned(_, kind, tells)) => Some((*kind, *tells, true)),
            // It is asked about by itself.
            Some(Look::Unsure) | None => None,
        };
        if let Some((kind, tells, waits)) = seen {
            self.seen.borrow_mut().push(Seen {
                row,
                kind,
                tells,
                waits,
            });
        }
        self.left.set(self.left.get().saturating_sub(1));
        if self.left.get() > 0 {
            return;
        }
        // Some can have been removed meanwhile.
        let mut seen = self.seen.take();
        seen.retain(|one| desk.holds(one.row));
        let files: Vec<(Kind, Tells)> = seen.iter().map(|one| (one.kind, one.tells)).collect();
        let waiting = seen.iter().filter(|one| one.waits);
        let rows: Vec<u32> = waiting.map(|one| one.row).collect();
        match question(&files, Doing::Add) {
            Some(asked) => desk.ask(Asked {
                number: self.number,
                rows,
                text: asked.text,
                clean: asked.clean,
                as_it_is: asked.as_it_is,
            }),
            None => desk.answer(&rows, true),
        }
    }
}

/// The server's own limit for a person's picture and the logo.
const MOST: f64 = 4. * 1024. * 1024.;
const WRONG: &str = "It has to be a PNG, JPEG, GIF, WebP or AVIF picture of at most 4 MB.";
const STUCK: &str = "Aulora can't remove the place and camera data from this picture, so it can't \
                     be used here. Choose another one.";

/// Why this can't become a picture that everybody sees. `size` is what is left
/// after cleaning. The server looks at the bytes again.
pub fn refusal(look: &Look, mime: &str, size: f64) -> Option<&'static str> {
    if !PICTURES.split(',').any(|own| own == mime) || size > MOST {
        return Some(WRONG);
    }
    matches!(look, Look::Unsure).then_some(STUCK)
}

/// What to say about one file that can't be cleaned, and the answer that lets
/// it go all the same.
pub fn unsure(care: Care) -> (String, &'static str) {
    if care == Care::Ask {
        (Doing::Add.warning(), Doing::Add.as_it_is())
    } else {
        (
            aulora_client_clean::WARNING.to_owned(),
            aulora_client_clean::SEND,
        )
    }
}
