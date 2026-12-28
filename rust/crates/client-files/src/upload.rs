//! An upload in parts, with its pauses. Parts are named by offset and length: nothing here
//! holds a byte of a file.
//!
//! The client sends `Start` itself. From the answer on, [`Upload::next`] says what leaves.
//! Keep [`Upload::record`] after every part, to go on after a restart.
use crate::trouble::{Trouble, again};
use aulora_api::{
    Id,
    attachments::{Discard, Finish, GetProgress, Place, Progress, Start, Started, Variant, part},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, ops::Range};

/// How many parts are on their way at once.
const AT_ONCE: usize = 3;

/// What a client keeps of an upload that isn't finished. It says nothing of the content.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub id: Id,
    pub place: Place,
    pub name: String,
    pub size: u64,
    /// When the file on the device last changed, if the device says.
    pub modified: Option<i64>,
    pub thumbnail_size: Option<u64>,
    pub part_size: u64,
    /// Parts that the server has.
    pub arrived: BTreeSet<Piece>,
}

impl Record {
    pub fn new(start: &Start, started: &Started, modified: Option<i64>) -> Self {
        Self {
            id: started.id.clone(),
            place: start.place.clone(),
            name: start.name.clone(),
            size: start.size,
            modified,
            thumbnail_size: start.thumbnail_size,
            part_size: started.part_size.max(1),
            arrived: BTreeSet::new(),
        }
    }

    /// Whether a file that somebody picks again is the one that this upload began with. A
    /// device that gives no time leaves name and size to decide.
    pub fn matches(&self, name: &str, size: u64, modified: Option<i64>) -> bool {
        let time = match (self.modified, modified) {
            (Some(own), Some(other)) => own == other,
            _ => true,
        };
        self.name == name && self.size == size && time
    }

    fn pieces(&self) -> impl Iterator<Item = Piece> + '_ {
        let of = |variant, size: u64| {
            let count = u32::try_from(size.div_ceil(self.part_size)).unwrap_or(u32::MAX);
            (0..count).map(move |index| Piece { variant, index })
        };
        let small = self.thumbnail_size.unwrap_or(0);
        // The small picture first, so that others see something soon.
        of(Variant::Thumbnail, small).chain(of(Variant::Original, self.size))
    }

    /// The bytes of a part, in the file or in the thumbnail.
    pub fn range(&self, piece: Piece) -> Range<u64> {
        let size = match piece.variant {
            Variant::Original => self.size,
            Variant::Thumbnail => self.thumbnail_size.unwrap_or(0),
        };
        let from = (u64::from(piece.index) * self.part_size).min(size);
        from..(from + self.part_size).min(size)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Piece {
    pub variant: Variant,
    pub index: u32,
}

/// One part to send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub piece: Piece,
    /// Where to `PUT` it.
    pub path: String,
    /// Which bytes of the file, or of the thumbnail.
    pub bytes: Range<u64>,
}

#[derive(Clone, Debug)]
pub enum Next {
    /// First of all after a break: what has arrived.
    Ask(GetProgress),
    Send(Part),
    Finish(Finish),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Running,
    /// Something failed. It goes on at this time.
    Waiting(u64),
    Paused,
    /// They have to sign in.
    SignIn,
    Done,
    /// It ran out, or they may not write there any more. The file has to be sent again
    /// from its beginning.
    Gone,
    Refused(String),
}

#[derive(Clone, Debug)]
pub struct Upload {
    record: Record,
    state: State,
    /// On their way.
    away: BTreeSet<Piece>,
    /// What has arrived has to be asked for first.
    ask: bool,
    asked: bool,
    finishing: bool,
    tries: u32,
}

impl Upload {
    pub fn new(record: Record) -> Self {
        Self {
            record,
            state: State::Running,
            away: BTreeSet::new(),
            ask: false,
            asked: false,
            finishing: false,
            tries: 0,
        }
    }

    /// Goes on with one from before a restart. Whether the file is still the same, says
    /// [`Record::matches`].
    pub fn resume(record: Record) -> Self {
        Self {
            ask: true,
            ..Self::new(record)
        }
    }

    pub fn record(&self) -> &Record {
        &self.record
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    /// What leaves now. Ask until it is `None`, and again after every answer and at the
    /// time of [`State::Waiting`].
    pub fn next(&mut self, now: u64) -> Option<Next> {
        if matches!(self.state, State::Waiting(until) if now >= until) {
            self.state = State::Running;
        }
        if self.state != State::Running || self.asked || self.finishing {
            return None;
        }
        let id = self.record.id.clone();
        if self.ask {
            self.asked = true;
            return Some(Next::Ask(GetProgress { id }));
        }
        if self.away.len() >= AT_ONCE {
            return None;
        }
        let missing =
            |piece: &Piece| !self.record.arrived.contains(piece) && !self.away.contains(piece);
        let piece = self.record.pieces().find(missing);
        if let Some(piece) = piece {
            self.away.insert(piece);
            return Some(Next::Send(Part {
                piece,
                path: part(&id, piece.variant, piece.index),
                bytes: self.record.range(piece),
            }));
        }
        if !self.away.is_empty() {
            return None;
        }
        self.finishing = true;
        Some(Next::Finish(Finish { id }))
    }

    /// The answer to [`Next::Ask`].
    pub fn progress(&mut self, found: &Progress) {
        let of = |variant, all: &[u32]| {
            let each = all.iter().map(move |index| Piece {
                variant,
                index: *index,
            });
            each.collect::<Vec<_>>()
        };
        self.record.arrived = of(Variant::Original, &found.original)
            .into_iter()
            .chain(of(Variant::Thumbnail, &found.thumbnail))
            .collect();
        (self.ask, self.asked, self.tries) = (false, false, 0);
        if found.finished {
            self.state = State::Done;
        }
    }

    /// The server has this part.
    pub fn arrived(&mut self, piece: Piece) {
        self.away.remove(&piece);
        self.record.arrived.insert(piece);
        self.tries = 0;
    }

    /// The answer to [`Next::Finish`]. From now on its ID can be used.
    pub fn finished(&mut self) {
        self.finishing = false;
        self.state = State::Done;
    }

    /// Something failed: a part, or the question or the end if there is no `piece`.
    pub fn failed(&mut self, piece: Option<Piece>, trouble: Trouble, now: u64) {
        match piece {
            Some(piece) => {
                self.away.remove(&piece);
            }
            None => {
                // An end that nobody answered can have worked. The question says so.
                self.ask |= self.finishing;
                (self.asked, self.finishing) = (false, false);
            }
        }
        if matches!(self.state, State::Done | State::Gone | State::Refused(_)) {
            return;
        }
        let paused = self.state == State::Paused;
        self.state = match trouble {
            Trouble::Gone => State::Gone,
            Trouble::Refused(why) | Trouble::Moved(why) => State::Refused(why),
            _ if paused => State::Paused,
            Trouble::SignIn => State::SignIn,
            Trouble::Later(_) | Trouble::Epoch => {
                let said = match trouble {
                    Trouble::Later(said) => said,
                    _ => None,
                };
                // Several that fail together are one failure.
                if !matches!(self.state, State::Waiting(_)) {
                    self.tries += 1;
                }
                State::Waiting(again(self.tries, said, now))
            }
        };
    }

    pub fn pause(&mut self) {
        if matches!(
            self.state,
            State::Running | State::Waiting(_) | State::SignIn
        ) {
            self.state = State::Paused;
        }
    }

    /// After a pause, after signing in, and as soon as there is a connection again.
    pub fn go_on(&mut self) {
        if matches!(
            self.state,
            State::Paused | State::Waiting(_) | State::SignIn
        ) {
            self.state = State::Running;
        }
    }

    /// Gives it up. `None` if there is nothing left to give up.
    pub fn cancel(&mut self) -> Option<Discard> {
        let there = !matches!(self.state, State::Done | State::Gone);
        self.state = State::Gone;
        there.then(|| Discard {
            id: self.record.id.clone(),
        })
    }

    /// Bytes that the server has, and all of them.
    pub fn bytes(&self) -> (u64, u64) {
        let length = |piece: &Piece| {
            let range = self.record.range(*piece);
            range.end - range.start
        };
        let all = self.record.size + self.record.thumbnail_size.unwrap_or(0);
        (self.record.arrived.iter().map(length).sum(), all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(size: u64, thumbnail_size: Option<u64>) -> Record {
        let start = Start {
            place: Place::Own,
            name: "a.pdf".into(),
            mime: "application/pdf".into(),
            size,
            dimensions: None,
            blurhash: None,
            thumbnail_size,
        };
        let started = Started {
            id: Id::new("u1").unwrap(),
            part_size: 10,
            parts: 3,
        };
        Record::new(&start, &started, Some(5))
    }

    /// The parts that leave now, as variant, index and bytes.
    fn sent(upload: &mut Upload, now: u64) -> Vec<(Piece, Range<u64>)> {
        let next = std::iter::from_fn(|| match upload.next(now) {
            Some(Next::Send(part)) => Some((part.piece, part.bytes)),
            Some(other) => panic!("{other:?}"),
            None => None,
        });
        next.collect()
    }

    fn piece(index: u32) -> Piece {
        Piece {
            variant: Variant::Original,
            index,
        }
    }

    #[test]
    fn a_file_leaves_in_parts_and_is_then_finished() {
        let mut upload = Upload::new(record(45, Some(4)));
        let first = sent(&mut upload, 0);
        let small = Piece {
            variant: Variant::Thumbnail,
            index: 0,
        };
        assert_eq!(
            first,
            [(small, 0..4), (piece(0), 0..10), (piece(1), 10..20)]
        );
        upload.arrived(piece(0));
        assert_eq!(sent(&mut upload, 0), [(piece(2), 20..30)]);
        assert_eq!(upload.bytes(), (10, 49));
        for done in [small, piece(1), piece(2)] {
            upload.arrived(done);
        }
        // The last one is shorter.
        assert_eq!(
            sent(&mut upload, 0),
            [(piece(3), 30..40), (piece(4), 40..45)]
        );
        upload.arrived(piece(4));
        assert!(upload.next(0).is_none(), "one is still on its way");
        upload.arrived(piece(3));
        assert!(matches!(upload.next(0), Some(Next::Finish(_))));
        assert!(upload.next(0).is_none(), "only once");
        upload.finished();
        assert_eq!((upload.state(), upload.bytes()), (&State::Done, (49, 49)));
        assert!(upload.cancel().is_none());
    }

    #[test]
    fn an_empty_file_is_only_finished() {
        let mut upload = Upload::new(record(0, None));
        assert!(matches!(upload.next(0), Some(Next::Finish(_))));
    }

    #[test]
    fn a_break_costs_a_pause_and_no_part_twice() {
        let mut upload = Upload::new(record(30, None));
        assert_eq!(sent(&mut upload, 0).len(), 3);
        upload.arrived(piece(1));
        for lost in [piece(0), piece(2)] {
            upload.failed(Some(lost), Trouble::Later(None), 100);
        }
        // Two that fail together wait once.
        assert_eq!(upload.state(), &State::Waiting(1100));
        assert!(upload.next(1099).is_none());
        let again = sent(&mut upload, 1100);
        assert_eq!(again, [(piece(0), 0..10), (piece(2), 20..30)]);
        upload.failed(Some(piece(0)), Trouble::Later(None), 2000);
        assert_eq!(upload.state(), &State::Waiting(4000));
        // The connection is back earlier.
        upload.go_on();
        assert_eq!(sent(&mut upload, 2001), [(piece(0), 0..10)]);
    }

    #[test]
    fn after_a_restart_only_the_rest_leaves() {
        let old = record(30, None);
        let text = serde_json::to_string(&old).unwrap();
        let old: Record = serde_json::from_str(&text).unwrap();
        assert!(old.matches("a.pdf", 30, Some(5)) && old.matches("a.pdf", 30, None));
        assert!(!old.matches("a.pdf", 30, Some(6)));
        assert!(!old.matches("a.pdf", 31, Some(5)) && !old.matches("b.pdf", 30, Some(5)));
        let mut upload = Upload::resume(old);
        assert!(matches!(upload.next(0), Some(Next::Ask(_))));
        assert!(upload.next(0).is_none(), "nothing leaves before the answer");
        upload.progress(&Progress {
            finished: false,
            original: vec![0, 2],
            thumbnail: vec![],
        });
        assert_eq!(sent(&mut upload, 0), [(piece(1), 10..20)]);
    }

    #[test]
    fn an_end_without_an_answer_is_asked_about() {
        let mut upload = Upload::new(record(5, None));
        sent(&mut upload, 0);
        upload.arrived(piece(0));
        assert!(matches!(upload.next(0), Some(Next::Finish(_))));
        upload.failed(None, Trouble::Later(None), 0);
        assert!(matches!(upload.next(1000), Some(Next::Ask(_))));
        upload.progress(&Progress {
            finished: true,
            original: vec![0],
            thumbnail: vec![],
        });
        assert_eq!(upload.state(), &State::Done);
    }

    #[test]
    fn whoever_pauses_or_cancels_is_obeyed() {
        let mut upload = Upload::new(record(30, None));
        sent(&mut upload, 0);
        upload.pause();
        // What was on its way still arrives or fails, and changes nothing about that.
        upload.arrived(piece(0));
        upload.failed(Some(piece(1)), Trouble::Later(None), 0);
        assert_eq!(upload.state(), &State::Paused);
        assert!(upload.next(1 << 40).is_none());
        upload.go_on();
        assert_eq!(sent(&mut upload, 0), [(piece(1), 10..20)]);
        assert_eq!(upload.cancel().unwrap().id.as_str(), "u1");
        assert!(upload.next(0).is_none());
        // A late answer doesn't bring it back.
        upload.failed(Some(piece(1)), Trouble::Later(None), 0);
        assert_eq!(upload.state(), &State::Gone);
    }

    #[test]
    fn a_refusal_ends_it_with_its_reason() {
        let mut upload = Upload::new(record(30, None));
        sent(&mut upload, 0);
        upload.failed(Some(piece(0)), Trouble::Refused("full".into()), 0);
        upload.failed(Some(piece(1)), Trouble::Later(None), 0);
        assert_eq!(upload.state(), &State::Refused("full".into()));
        assert!(upload.next(1 << 40).is_none());
    }
}
