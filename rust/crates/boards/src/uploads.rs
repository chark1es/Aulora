//! Files on their way to a card. `aulora_client_files::upload` decides which part leaves
//! next. Nothing in here holds a file, and none of it outlives the app: ask before it ends.

use std::ops::Range;

use aulora_api::{
    Id,
    attachments::{Discard, Place, Start, Started, Variant},
    board::AttachFile,
};
use aulora_client_files::{
    Trouble,
    trouble::again,
    upload::{Next, Piece, Record, State, Upload},
};
use aulora_conversation::{Added, Going, Picked};

use crate::{Act, Question};

/// How often a whole upload begins again by itself.
const TRIES: u32 = 4;

const UNREADABLE: &str = "This file can’t be read any more. Add it again.";
const GIVEN_UP: &str = "The server doesn’t keep this file. Try again later.";

/// A part of a file that the app has to read, for [`Boards::read`](crate::Boards::read).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Read {
    pub file: u64,
    /// As in [`Picked::source`].
    pub source: String,
    /// The file itself, or the small picture of it.
    pub variant: Variant,
    pub bytes: Range<u64>,
    pub(crate) upload: Id,
    pub(crate) piece: Piece,
    pub(crate) path: String,
}

#[derive(Debug)]
enum Stage {
    /// It may say where it was taken. Nothing of it leaves before someone has agreed.
    Asks,
    /// The server has to hear of it, not before this time.
    Due(u64),
    Starting,
    Up(Box<Upload>),
    /// It is there under this ID, and isn't on the card yet. Not before this time.
    There(Id, u64),
    Attaching(Id),
    Failed(String),
}

#[derive(Debug)]
pub(crate) struct Sending {
    pub number: u64,
    pub board: Id,
    pub card: Id,
    pub picked: Picked,
    stage: Stage,
    tries: u32,
}

/// What an upload wants next.
#[derive(Debug, PartialEq)]
pub(crate) enum Move {
    Act(Box<Act>),
    Ask(Question),
    Read(Read),
}

impl Sending {
    pub(crate) fn new(number: u64, board: Id, card: Id, picked: Picked, asks: bool) -> Self {
        Self {
            number,
            board,
            card,
            picked,
            stage: if asks { Stage::Asks } else { Stage::Due(0) },
            tries: 0,
        }
    }

    fn start(&self) -> Start {
        Start {
            place: Place::Board(self.board.clone()),
            name: self.picked.name.clone(),
            mime: self.picked.mime.clone(),
            size: self.picked.size,
            dimensions: self.picked.dimensions.clone(),
            blurhash: None,
            thumbnail_size: self.picked.thumbnail_size,
        }
    }

    /// Ask until it is nothing, after every answer and at [`Sending::wake`]. Only while there
    /// is a connection.
    pub(crate) fn next(&mut self, now: u64) -> Option<Move> {
        match &mut self.stage {
            Stage::Due(at) if *at <= now => {
                self.stage = Stage::Starting;
                Some(Move::Act(Box::new(self.start().into())))
            }
            Stage::There(id, at) if *at <= now => {
                let file = id.clone();
                self.stage = Stage::Attaching(file.clone());
                let card = self.card.clone();
                Some(Move::Act(Box::new(AttachFile { card, file }.into())))
            }
            Stage::Up(upload) => Some(match upload.next(now)? {
                Next::Ask(question) => Move::Ask(question.into()),
                Next::Finish(finish) => Move::Act(Box::new(finish.into())),
                Next::Send(part) => Move::Read(Read {
                    file: self.number,
                    source: self.picked.source.clone(),
                    variant: part.piece.variant,
                    bytes: part.bytes,
                    upload: upload.record().id.clone(),
                    piece: part.piece,
                    path: part.path,
                }),
            }),
            _ => None,
        }
    }

    pub(crate) fn wake(&self) -> Option<u64> {
        match &self.stage {
            Stage::Due(at) | Stage::There(_, at) => Some(*at),
            Stage::Up(upload) => match upload.state() {
                State::Waiting(until) => Some(*until),
                _ => None,
            },
            _ => None,
        }
    }

    /// The upload with this ID, unless it began again since.
    pub(crate) fn upload(&mut self, id: &Id) -> Option<&mut Upload> {
        match &mut self.stage {
            Stage::Up(upload) if upload.record().id == *id => Some(upload),
            _ => None,
        }
    }

    pub(crate) fn has(&self, id: &Id) -> bool {
        matches!(&self.stage, Stage::Up(upload) if upload.record().id == *id)
    }

    pub(crate) fn started(&mut self, started: &Started) {
        if matches!(self.stage, Stage::Starting) {
            let record = Record::new(&self.start(), started, self.picked.modified);
            self.stage = Stage::Up(Box::new(Upload::new(record)));
        }
    }

    /// All of it is there.
    pub(crate) fn finished(&mut self, id: &Id) {
        if let Some(upload) = self.upload(id) {
            upload.finished();
            self.stage = Stage::There(id.clone(), 0);
        }
    }

    /// Something of it failed outside of [`Upload`]: the start, or putting it on the card.
    pub(crate) fn failed(&mut self, trouble: Trouble, now: u64) {
        self.tries += 1;
        let at = |tries, said| again(tries, said, now);
        self.stage = match (trouble, &self.stage) {
            (Trouble::Refused(why) | Trouble::Moved(why), _) => Stage::Failed(why),
            _ if self.tries > TRIES => Stage::Failed(GIVEN_UP.to_owned()),
            (Trouble::Later(said), Stage::Attaching(id)) => {
                Stage::There(id.clone(), at(self.tries, said))
            }
            (Trouble::Later(said), _) => Stage::Due(at(self.tries, said)),
            (Trouble::Epoch | Trouble::SignIn, Stage::Attaching(id)) => {
                Stage::There(id.clone(), at(self.tries, None))
            }
            _ => Stage::Due(at(self.tries, None)),
        };
    }

    /// What became of the upload itself after an answer. It can be over in several ways.
    pub(crate) fn look(&mut self, now: u64) {
        let Stage::Up(upload) = &self.stage else {
            return;
        };
        match upload.state() {
            // The server took it, and only its answer was lost.
            State::Done => self.stage = Stage::There(upload.record().id.clone(), 0),
            State::Gone => self.failed(Trouble::Gone, now),
            State::Refused(why) => self.stage = Stage::Failed(why.clone()),
            _ => {}
        }
    }

    pub(crate) fn unreadable(&mut self) -> Option<Discard> {
        let gone = self.on_server();
        self.stage = Stage::Failed(UNREADABLE.to_owned());
        gone
    }

    /// The connection is there again.
    pub(crate) fn go_on(&mut self) {
        match &mut self.stage {
            Stage::Up(upload) => upload.go_on(),
            Stage::Due(at) | Stage::There(_, at) => *at = 0,
            _ => {}
        }
    }

    /// Someone sends it although it may say where it was taken.
    pub(crate) fn anyway(&mut self) {
        if matches!(self.stage, Stage::Asks) {
            self.stage = Stage::Due(0);
        }
    }

    /// Once more, from its beginning.
    pub(crate) fn again(&mut self) {
        if matches!(self.stage, Stage::Failed(_)) {
            (self.stage, self.tries) = (Stage::Due(0), 0);
        }
    }

    /// What the server has of it, to give up.
    pub(crate) fn on_server(&mut self) -> Option<Discard> {
        match &mut self.stage {
            Stage::Up(upload) => upload.cancel(),
            Stage::There(id, _) => Some(Discard { id: id.clone() }),
            _ => None,
        }
    }

    pub(crate) fn has_failed(&self) -> bool {
        matches!(self.stage, Stage::Failed(_))
    }

    /// `rests` if there is no connection.
    pub(crate) fn added(&self, rests: bool) -> Added {
        let size = self.picked.size;
        let sending = |(done, all), stops: bool| Going::Sending {
            done,
            all,
            waits: rests || stops,
        };
        Added {
            file: self.number,
            name: self.picked.name.clone(),
            size: Some(size),
            going: match &self.stage {
                Stage::Asks => Going::Asks,
                Stage::Due(_) | Stage::Starting => sending((0, size), self.tries > 0),
                Stage::Up(upload) => sending(upload.bytes(), *upload.state() != State::Running),
                Stage::There(..) | Stage::Attaching(_) => sending((size, size), self.tries > 0),
                Stage::Failed(why) => Going::Failed(why.clone()),
            },
        }
    }
}
