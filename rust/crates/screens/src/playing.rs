//! The film or the sound that someone plays. There is one at most, so a new one ends the last
//! one by itself. It is loaded into a copy of its own, and its bytes decide whether a player of
//! the system gets it. The copy goes when nobody needs it any more.

use std::{fs::File, path::PathBuf};

use aulora_account::{Do, Now};
use aulora_api::{
    Id,
    attachments::{PART, Variant},
};
use aulora_conversation::About;
use aulora_media_kind::{Kind, Refused, kind};

use crate::{
    Client, Pane,
    files::{Chore, size},
};

const UNKNOWN: &str = "Aulora can’t play this kind of file. Save it to open it in another app.";
const ELSEWHERE: &str = "This file takes parts of itself from somewhere else, so Aulora doesn’t \
    play it.";
const UNREAD: &str = "This file can’t be read any more. Try again.";
const IN_CALL: &str = "Films and sounds don’t play during a call.";

/// A copy that a player can have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    /// It ends in what the file really is.
    pub path: PathBuf,
    pub kind: Kind,
}

impl Track {
    /// Looks at a file that has arrived, and gives it the ending that a player goes by. Away
    /// from the main thread. If no player gets it, it says why.
    pub(crate) fn of(path: PathBuf) -> Result<Self, String> {
        let found = File::open(&path).and_then(|mut file| kind(&mut file));
        let kind = match found {
            Ok(Ok(kind)) => kind,
            Ok(Err(Refused::Unknown)) => return Err(UNKNOWN.into()),
            Ok(Err(Refused::Elsewhere)) => return Err(ELSEWHERE.into()),
            Err(_) => return Err(UNREAD.into()),
        };
        let named = path.with_extension(kind.ending);
        std::fs::rename(&path, &named).map_err(|_| UNREAD)?;
        Ok(Self { path: named, kind })
    }
}

enum State {
    Loading {
        load: u64,
        /// In bytes.
        done: u64,
    },
    There(Track),
    Failed(String),
}

pub(crate) struct Playing {
    account: u64,
    file: Id,
    state: State,
}

/// What a file's screen says about it.
pub(crate) enum Stage {
    /// Nobody has pressed Play.
    Idle,
    /// How far it is, in words.
    Loading(String),
    There,
    Failed(String),
}

impl Client {
    /// What the app's player has. It stands on the screen whose
    /// [`Shape::plays`](crate::view::Shape::plays) names its file, and begins by itself there.
    /// Drop the player with that screen.
    pub fn track(&self) -> Option<&Track> {
        match &self.playing.as_ref()?.state {
            State::There(track) => Some(track),
            _ => None,
        }
    }

    /// Whether the player may go on. Look after every call, and pause it if not. It never goes
    /// on by itself: someone presses Play again.
    pub fn may_play(&self) -> bool {
        let Some(playing) = &self.playing else {
            return false;
        };
        let is_covered = self.accounts.enter().is_some() || self.is_sharing();
        let is_there = self.panes.here() == Some(&playing.account)
            && matches!(self.panes.top(), Some(Pane::File(_, file)) if *file == playing.file);
        self.is_shown && is_there && !is_covered && !self.is_in_call()
    }

    fn is_in_call(&self) -> bool {
        // From the moment of joining, when the call takes the phone's sound.
        self.call().is_some_and(|call| call.is_on())
    }

    /// Someone presses Play on the screen of a file.
    pub(crate) fn play(&mut self, account: u64, file: &Id, now: Now) -> Vec<Do> {
        if self.is_in_call() {
            self.tell(IN_CALL);
            return vec![];
        }
        self.stop_playing();
        // The last thing that was said there is over.
        self.notice = None;
        let Some(owner) = self.owner(account).map(str::to_owned) else {
            return vec![];
        };
        let (load, out) = self.load(account, file, Variant::Original, now);
        if let Some(load) = load {
            // Before its first part, which can be among the chores already.
            let fetch = Chore::Fetch {
                account,
                load,
                owner,
            };
            self.rooms.chores.insert(0, fetch);
            self.playing = Some(Playing {
                account,
                file: file.clone(),
                state: State::Loading { load, done: 0 },
            });
        }
        out
    }

    /// Nobody wants it any more. Its copy goes, also if it is half there.
    pub(crate) fn stop_playing(&mut self) {
        let Some(Playing { account, state, .. }) = self.playing.take() else {
            return;
        };
        match state {
            State::Loading { load, .. } => {
                self.stop(account, load);
                self.rooms.chores.push(Chore::Drop { account, load });
            }
            State::There(track) => self.rooms.chores.push(Chore::Forget { path: track.path }),
            State::Failed(_) => {}
        }
    }

    /// What came of loading it: [`Done::Track`](crate::chores::Done::Track).
    pub fn loaded_track(
        &mut self,
        account: u64,
        load: u64,
        what: Result<Track, String>,
        now: Now,
    ) -> Vec<Do> {
        let own = self.playing.as_mut().filter(|own| {
            own.account == account
                && matches!(own.state, State::Loading { load: own, .. } if own == load)
        });
        match (own, what) {
            (Some(own), Ok(track)) => own.state = State::There(track),
            (Some(own), Err(why)) => own.state = State::Failed(why),
            // It came too late, and nobody else knows of this copy.
            (None, Ok(track)) => self.rooms.chores.push(Chore::Forget { path: track.path }),
            (None, Err(_)) => {}
        }
        let mut out = vec![];
        self.settled(&mut out, now);
        out
    }

    /// The system's player can't play what it was given.
    pub fn cannot_play(&mut self) {
        let Some(track) = self.track() else { return };
        let words = track.kind.words();
        let why = format!(
            "This phone has nothing that plays {words}, or the file is damaged. Save it to open it \
             in another app."
        );
        let path = track.path.clone();
        self.rooms.chores.push(Chore::Forget { path });
        if let Some(playing) = &mut self.playing {
            playing.state = State::Failed(why);
        }
    }

    /// Another part of a file is written.
    pub(crate) fn count_part(&mut self, account: u64, written: u64) {
        if let Some(Playing {
            account: own,
            state: State::Loading { load, done },
            ..
        }) = &mut self.playing
            && (*own, *load) == (account, written)
        {
            *done += PART;
        }
    }

    pub(crate) fn how_it_plays(&self, account: u64, file: &Id, all: u64) -> Stage {
        let own = self.playing.as_ref();
        let own = own.filter(|own| own.account == account && own.file == *file);
        match own.map(|own| &own.state) {
            None => Stage::Idle,
            Some(State::Loading { done, .. }) => {
                // In steps of ten, because a screen reader says each of them. It is only
                // complete once the player has it.
                let tenths = u128::from(*done) * 10 / u128::from(all.max(1));
                Stage::Loading(format!("Loading, {}% of {}", tenths.min(9) * 10, size(all)))
            }
            Some(State::There(_)) => Stage::There,
            Some(State::Failed(why)) => Stage::Failed(why.clone()),
        }
    }

    /// Ends it once its screen is closed, or this person may not see the file any more.
    pub(crate) fn check_playing(&mut self) {
        let Some(Playing { account, file, .. }) = &self.playing else {
            return;
        };
        let is_it = |pane: &Pane| matches!(pane, Pane::File(_, own) if own == file);
        let is_open = self.panes.open(account).iter().any(is_it);
        let talks = self.rooms.talks(*account);
        let is_here = talks.is_some_and(|talks| matches!(talks.file(file), About::Here(_)));
        if !is_open || !is_here {
            self.stop_playing();
        }
    }
}
