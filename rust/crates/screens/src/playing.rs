//! The film or the sound that someone plays, in the row of its message or on its own screen, or one
//! of Drive on the screen of the file. There is one at most, so a new one ends the last one by
//! itself. It is loaded into a copy of its own, and its bytes decide whether a player of the system
//! gets it. That begins as soon as the parts are here that it needs, and says which one it waits
//! for. The copy has no name on the disk, and is gone with whoever plays it.

use std::hash::{DefaultHasher, Hash as _, Hasher as _};

use aulora_account::{Do, Now};
use aulora_api::{Id, attachments::Variant};
use aulora_conversation::About;
use aulora_media_kind::{Coming, Kind, Refused};

use crate::{
    Client, Pane, drive,
    files::{Chore, Kind as Of, size},
    pictures::What,
    view::{Action, Button, Shape, View},
};

const UNKNOWN: &str = "Aulora can’t play this kind of file. Save it to open it in another app.";
const ELSEWHERE: &str = "This file takes parts of itself from somewhere else, so Aulora doesn’t \
    play it.";
const UNREAD: &str = "This file can’t be read any more. Try again.";
const IN_CALL: &str = "Films and sounds don’t play during a call.";

/// Why no player gets it, for the person.
pub(crate) fn why(refused: Refused) -> &'static str {
    match refused {
        Refused::Unknown => UNKNOWN,
        Refused::Elsewhere => ELSEWHERE,
        Refused::Unread => UNREAD,
    }
}

/// What a player reads. The rest of it can still be on its way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Track {
    /// Another one whenever something else plays, so compare this.
    pub coming: Coming,
    pub kind: Kind,
    /// A player gave it up before all of it was here, and gets it once more.
    pub is_second: bool,
}

/// Another part of it is here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Came {
    /// Once enough is here to know what it is.
    pub track: Option<Track>,
    /// How much is here, in bytes.
    pub done: u64,
    /// Where the part begins that has to come next. Nothing once all of it is here.
    pub next: Option<u64>,
}

/// How far the one is that someone wants to hear or see.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Stage {
    /// Nobody has pressed Play.
    Idle,
    /// How far it is, in words.
    Loading(String),
    /// The player of [`Client::track`] is for this one.
    There,
    /// Why it doesn't play.
    Failed(String),
}

impl Stage {
    /// What the button of it does, and what it is called. Once the player has it, its button is
    /// the player's own: Play or Pause, without the client.
    pub fn press(&self, account: u64, file: &What) -> Option<(Action, &'static str)> {
        let play = || Action::Play(account, file.clone());
        match self {
            Self::Idle => Some((play(), "Play")),
            Self::Loading(_) => Some((Action::StopPlaying, "Stop")),
            Self::Failed(_) => Some((play(), "Try again")),
            Self::There => None,
        }
    }

    /// What it has to say.
    pub fn words(&self) -> Option<&str> {
        match self {
            Self::Loading(words) | Self::Failed(words) => Some(words),
            Self::Idle | Self::There => None,
        }
    }
}

/// How far a player is, in seconds, such as 3:07 of 1:02:30. Only the first without a length.
pub fn clock(at: u64, length: Option<u64>) -> String {
    let one = |all: u64| {
        let (hours, minutes, seconds) = (all / 3600, all / 60 % 60, all % 60);
        if hours > 0 {
            format!("{hours}:{minutes:02}:{seconds:02}")
        } else {
            format!("{minutes}:{seconds:02}")
        }
    };
    match length {
        Some(length) => format!("{} / {}", one(at.min(length)), one(length)),
        None => one(at),
    }
}

/// The same for a screen reader, which would read 3:07 as a time of the day.
pub fn spoken_clock(at: u64, length: Option<u64>) -> String {
    let one = |all: u64| {
        let parts = [
            (all / 3600, "hour"),
            (all / 60 % 60, "minute"),
            (all % 60, "second"),
        ];
        let parts = parts.into_iter().filter(|(count, _)| *count > 0);
        let parts = parts.map(|(count, unit)| match count {
            1 => format!("1 {unit}"),
            count => format!("{count} {unit}s"),
        });
        let words = parts.collect::<Vec<_>>().join(" ");
        if words.is_empty() {
            "0 seconds".to_owned()
        } else {
            words
        }
    };
    match length {
        Some(length) => format!("{} of {}", one(at.min(length)), one(length)),
        None => one(at),
    }
}

enum State {
    /// So many bytes are here, and it isn't known yet what they are.
    Loading(u64),
    /// The same, but a player gave it up already. Another one gets it with the last part.
    Waiting(u64),
    There(Track),
    Failed(String),
}

pub(crate) struct Playing {
    account: u64,
    file: What,
    /// All of it, in bytes.
    size: u64,
    /// The screen that someone began it on.
    place: Pane,
    /// Until all of it is here.
    load: Option<u64>,
    /// The player got it before that.
    is_early: bool,
    state: State,
}

impl Playing {
    /// Whether this screen shows it: where it began, or one of the file itself.
    fn is_on(&self, pane: &Pane) -> bool {
        let is_own = match (&self.file, pane) {
            (What::Message(file, _), Pane::File(_, own) | Pane::Film(_, own)) => file == own,
            (
                What::Drive(file, _),
                Pane::Drive(drive::Pane::File(own) | drive::Pane::Film(own)),
            ) => file == own,
            _ => false,
        };
        is_own || *pane == self.place
    }

    /// Whether it is this one. A newer version of a file in Drive doesn't end the one that plays.
    fn is(&self, account: u64, file: &What) -> bool {
        let is_same = match (&self.file, file) {
            (What::Drive(own, _), What::Drive(other, _)) => own == other,
            (own, other) => own == other,
        };
        self.account == account && is_same
    }
}

impl Client {
    /// What the app's player has. It stands in the row of the message whose
    /// [`File::plays`](crate::files::File::plays) is [`Stage::There`], and on the screen whose
    /// [`Shape::plays`] names its file. It begins by itself.
    pub fn track(&self) -> Option<&Track> {
        match &self.playing.as_ref()?.state {
            State::There(track) => Some(track),
            _ => None,
        }
    }

    /// Whether the player may go on. Look after everything that happens, and pause it if not. It
    /// never goes on by itself: someone presses Play again.
    pub fn may_play(&self) -> bool {
        let Some(playing) = &self.playing else {
            return false;
        };
        let is_covered = self.accounts.enter().is_some() || self.is_sharing();
        let is_there = self.panes.here() == Some(&playing.account)
            && self.panes.top().is_some_and(|top| playing.is_on(top));
        // Whoever is called hears that.
        let rings = self.ringing().is_some_and(|ringing| ringing.makes_sound);
        self.is_shown && is_there && !is_covered && !rings && !self.is_in_call()
    }

    /// Someone presses Play, in the row of a message or on the screen of the file.
    pub(crate) fn play(&mut self, account: u64, file: &What, now: Now) -> Vec<Do> {
        if self.is_in_call() {
            self.tell(IN_CALL);
            return vec![];
        }
        self.stop_playing();
        // The last thing that was said there is over.
        self.notice = None;
        let owner = self.owner(account).map(str::to_owned);
        let size = self.size_of(account, file);
        let place = self.panes.top().cloned();
        let (Some(owner), Some(size), Some(place)) = (owner, size, place) else {
            return vec![];
        };
        let (load, out) = self.load(account, file, 0, now);
        if let Some(load) = load {
            // Before its first part, which can be among the chores already.
            let fetch = Chore::Fetch {
                account,
                load,
                owner,
                size,
            };
            self.rooms.chores.insert(0, fetch);
            self.playing = Some(Playing {
                account,
                file: file.clone(),
                size,
                place,
                load: Some(load),
                is_early: false,
                state: State::Loading(0),
            });
        }
        out
    }

    /// Nothing if it isn't there any more, or this person may not see it.
    fn size_of(&self, account: u64, file: &What) -> Option<u64> {
        match file {
            What::Message(file, Variant::Original) => match self.rooms.talks(account)?.file(file) {
                About::Here(file) => Some(file.size),
                _ => None,
            },
            What::Drive(file, _) => {
                let drive = self.sections.drive.of(account)?.drive();
                u64::try_from(drive.file(file)?.file()?.size).ok()
            }
            What::Message(..) | What::Page(..) => None,
        }
    }

    /// Nobody wants it any more, and nothing of it stays.
    pub(crate) fn stop_playing(&mut self) {
        if let Some(playing) = self.playing.take() {
            self.end_load(playing.account, playing.load);
        }
    }

    /// Nobody asks for the rest of it any more.
    fn leave_load(&mut self, account: u64, load: u64, now: Now) -> Vec<Do> {
        if drive::is_load(load) {
            return self.leave_of_drive(account, load, now);
        }
        self.rooms.stop(account, load);
        vec![]
    }

    /// The rest needn't come any more. A player that waits for it is let go.
    fn end_load(&mut self, account: u64, load: Option<u64>) {
        if let Some(load) = load {
            // This can come from what goes through everything that waits, which sends it too.
            let out = self.leave_load(account, load, self.now);
            self.owed.extend(out);
            self.rooms.chores.push(Chore::Drop { account, load });
        }
    }

    /// What came of a part of it: [`Done::Track`](crate::chores::Done::Track).
    pub fn loaded_track(
        &mut self,
        account: u64,
        load: u64,
        what: Result<Came, String>,
        now: Now,
    ) -> Vec<Do> {
        let own = self.playing.as_mut();
        let own = own.filter(|own| (own.account, own.load) == (account, Some(load)));
        // Otherwise it came too late, and goes by itself.
        let Some(own) = own else { return vec![] };
        let next = match what {
            Ok(Came { track, done, next }) => {
                match (&own.state, track) {
                    (State::There(_), _) => {}
                    (State::Waiting(_), _) if next.is_some() => own.state = State::Waiting(done),
                    (State::Waiting(_), Some(track)) => {
                        own.state = State::There(Track {
                            is_second: true,
                            ..track
                        });
                    }
                    (_, Some(track)) => {
                        own.is_early = next.is_some();
                        own.state = State::There(track);
                    }
                    (_, None) => own.state = State::Loading(done),
                }
                next
            }
            Err(why) => {
                own.state = State::Failed(why.clone());
                self.tell_failed(&why);
                None
            }
        };
        if let Some(next) = next {
            // Whoever waits for a part decides which one comes.
            if drive::is_load(load) {
                return self.wants_of_drive(account, load, next, now);
            }
            return self.files(account, now, |talks, accounts| {
                talks.wrote_and_wants(accounts, load, next, now)
            });
        }
        if let Some(own) = &mut self.playing {
            own.load = None;
        }
        let mut out = self.leave_load(account, load, now);
        self.settled(&mut out, now);
        out
    }

    /// The system's player can't play what it was given. Some files only play once they are whole,
    /// and a player may not want to wait for a part. So that only counts if it had all of it.
    pub fn cannot_play(&mut self) {
        let Some(track) = self.track().cloned() else {
            return;
        };
        if let Some(playing) = self.playing.as_mut().filter(|own| own.is_early) {
            playing.is_early = false;
            playing.state = match playing.load {
                Some(_) => State::Waiting(track.coming.done()),
                None => State::There(Track {
                    is_second: true,
                    ..track
                }),
            };
            return;
        }
        self.no_player();
    }

    /// The system has no player for what it is, and wouldn't have one for the whole file either.
    /// So the rest needn't come.
    pub fn no_player(&mut self) {
        let Some(track) = self.track() else { return };
        let words = track.kind.words();
        let why = format!(
            "This phone has nothing that plays {words}, or the file is damaged. Save it to open it \
             in another app."
        );
        if let Some(playing) = &mut self.playing {
            playing.state = State::Failed(why.clone());
            let (account, load) = (playing.account, playing.load.take());
            self.end_load(account, load);
            self.tell_failed(&why);
        }
    }

    /// The row of a message has the words too, but a screen reader only hears the line above all
    /// of them. The file's own screen has just that line.
    fn tell_failed(&mut self, why: &str) {
        let playing = self.playing.as_ref();
        let place = playing.map(|playing| &playing.place);
        if matches!(place, Some(Pane::Room(_))) && place == self.panes.top() {
            self.tell(why);
        }
    }

    /// Of a file in a message. Nothing for one that no player could have.
    pub(crate) fn how_it_plays(&self, account: u64, file: &Id, kind: Option<Of>) -> Option<Stage> {
        kind.filter(|kind| matches!(kind, Of::Video | Of::Sound))?;
        Some(self.stage_of(account, &What::message(file)))
    }

    fn stage_of(&self, account: u64, file: &What) -> Stage {
        let own = self.playing.as_ref().filter(|own| own.is(account, file));
        let Some(own) = own else { return Stage::Idle };
        match &own.state {
            State::Loading(done) | State::Waiting(done) => {
                // In steps of ten, because a screen reader says each of them.
                let tenths = u128::from(*done) * 10 / u128::from(own.size.max(1));
                let all = size(own.size);
                Stage::Loading(format!("Loading, {}% of {all}", tenths.min(9) * 10))
            }
            State::There(_) => Stage::There,
            State::Failed(why) => Stage::Failed(why.clone()),
        }
    }

    /// Puts the button and the player onto the screen of a film or a sound in Drive.
    pub(crate) fn with_player(&self, account: u64, file: &What, view: &mut View) {
        let stage = self.stage_of(account, file);
        if let Some((does, label)) = stage.press(account, file) {
            let button = match stage {
                Stage::Idle => Button::main(does, label),
                _ => Button::other(does, label),
            };
            view.shape.buttons.insert(0, button);
        }
        if let Some(words) = stage.words() {
            view.status = Some(words.to_owned());
        }
        // The version that plays, also if there is a newer one by now. It stays the same screen.
        let own = self.playing.as_ref().filter(|_| stage == Stage::There);
        view.shape.plays = own.map(|own| (account, own.file.clone()));
    }

    /// Another number for a message whenever its film or its sound is further. Zero for all that
    /// play nothing.
    pub(crate) fn plays_look(&self, account: u64, files: &[Id]) -> u64 {
        let own = self.playing.as_ref();
        let own = own.filter(|own| own.account == account);
        let Some(What::Message(file, _)) = own.map(|own| &own.file) else {
            return 0;
        };
        if !files.contains(file) {
            return 0;
        }
        let look = self.how_it_plays(account, file, Some(Of::Sound));
        let mut hasher = DefaultHasher::new();
        (file, look).hash(&mut hasher);
        hasher.finish()
    }

    /// The film alone, as large as the window. Where nothing plays, the file's own screen says
    /// why.
    pub(crate) fn film(&self, account: u64, file: &Id, notice: Option<String>) -> View {
        alone(self.file(account, file, notice))
    }

    /// Ends it once its screens are closed, or this person may not see the file any more.
    pub(crate) fn check_playing(&mut self) {
        let Some(playing) = &self.playing else {
            return;
        };
        let mut open = self.panes.open(&playing.account).iter();
        let is_open = open.any(|pane| playing.is_on(pane));
        if !is_open || self.size_of(playing.account, &playing.file).is_none() {
            self.stop_playing();
        }
    }
}

/// Only the film of such a screen, if one plays there.
pub(crate) fn alone(mut view: View) -> View {
    if view.shape.plays.is_some() {
        view.shape = Shape {
            title: view.shape.title,
            goes_back: true,
            plays: view.shape.plays,
            is_film: true,
            ..Shape::default()
        };
    }
    view
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_is_written_and_said() {
        assert_eq!(clock(3, Some(30)), "0:03 / 0:30");
        assert_eq!(clock(187, Some(3_750)), "3:07 / 1:02:30");
        // Some players go a little further than the end.
        assert_eq!(clock(31, Some(30)), "0:30 / 0:30");
        assert_eq!(clock(61, None), "1:01");
        assert_eq!(spoken_clock(0, Some(61)), "0 seconds of 1 minute 1 second");
        assert_eq!(spoken_clock(7_325, None), "2 hours 2 minutes 5 seconds");
    }
}
