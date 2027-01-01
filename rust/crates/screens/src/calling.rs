//! Calls, for both phones: who is in one, what someone can do there, and the pictures on its
//! stage. `aulora-calls` runs the engine and has the words, and `aulora-client-calls` knows who
//! stands where.

use std::{
    collections::{BTreeMap, BTreeSet},
    mem,
};

use aulora_account::{Account, Do, Now};
use aulora_api::{
    Id,
    access::{ChannelKind, Permission},
    calls::Call as Live,
};
use aulora_calls::{Calls, MakeHosts, Service, words};
use aulora_client_calls::stage::{Kind, Stage, Tile};
use aulora_client_notices::Cue as Bell;
/// A short sound in a call, which the app computes and plays.
pub use aulora_media::audio::Cue;
use aulora_media::{
    control::{CallId, CallKind, CallSnapshot, Generation, JoinTarget, Refusal},
    engine::{CallView, Command, Engine, ParticipantView, Phase, TileKey},
    quality::Stage as Reduction,
    session::TranscriptNotice,
    settings::CameraResolution,
    transport::Source,
};

use crate::{
    Client, Pane,
    before::way_in,
    camera::{Camera, Own, trouble},
    chat::Hint,
    own_screen::{self, OwnScreen},
    rows::List,
    seeing::{Seen, main},
    tuning::Tuning,
    view::{Action, Button, Face, Shape, Sign, View},
};

const NO_MICROPHONE: &str =
    "You can listen. To be heard, allow the microphone in this phone’s settings.";
pub(crate) const STILL_TAKEN: &str =
    "Something else still has the sound. Try again when it is over.";
const TAKEN: &str = "Another app needed the sound, so you left the call.";

/// What someone does in a call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    /// Shows who is in the call of this channel, with the way into it.
    Look(Id),
    /// Starts the call of this channel, or joins the one that it has.
    Join(Id),
    /// Takes this call that rings. It leaves the one that someone is in.
    Answer(Id),
    Decline(Id),
    Leave,
    Mute(bool),
    /// Takes the sound back from whatever interrupted the call.
    GoOn,
    /// Turns the sound of the others off or on.
    Deafen(bool),
    /// For push-to-talk: the button is held down, or was let go. A screen reader can't hold one,
    /// so there each press turns it around: see [`Call::is_talking`].
    Talk(bool),
    /// Undoes what a poor connection did to the camera.
    UndoReduction,
    /// They have read that, and it may stay so.
    AcceptReduction,
    /// Shows whom they hear, and what else can be changed in a call.
    Adjust,
    /// Whether this person alone hears someone, by the ID of that person.
    Hear(String, bool),
    /// To be heard only while the button is held.
    PushToTalk(bool),
    /// To come into every call with the camera on.
    JoinSeen(bool),
    /// To see oneself as in a mirror.
    Mirror(bool),
    /// How large the picture of their camera is at most.
    Quality(CameraResolution),
    /// Yes to moving the call here from another device.
    TakeOver,
    /// Yes to putting everyone out who isn’t invited to the meeting.
    PutOut,
    /// Closes a question, or what became of the last call.
    Dismiss,
    /// Puts a picture in front, or back.
    Pin(Tile),
    /// Whether someone comes into every call with their microphone off.
    JoinMuted(bool),
    Camera(bool),
    /// The front camera instead of the one at the back, or the other way round.
    TurnAround,
    /// Shows one picture in a small window, over everything.
    Float,
    /// They want the camera on, although everyone will see what is behind them.
    Reveal,
    /// Shows others the screen of this phone, once the system has asked, or stops that.
    Share(bool),
}

impl Act {
    /// Whether it lets somebody be heard or seen. See
    /// [`Action::is_costly`](crate::view::Action::is_costly).
    pub fn is_costly(&self) -> bool {
        matches!(
            self,
            Self::Join(_)
                | Self::Answer(_)
                | Self::TakeOver
                | Self::PutOut
                | Self::Mute(false)
                | Self::Talk(_)
                | Self::Camera(true)
                | Self::Reveal
                | Self::Share(true)
        )
    }
}

/// A call that someone hasn't answered yet. It lies over everything, in every workspace.
#[derive(Clone, Debug, PartialEq)]
pub struct Ringing {
    pub account: u64,
    pub call: Id,
    /// Who calls.
    pub title: String,
    /// Where, and what becomes of the call that someone is in.
    pub text: String,
    pub face: Face,
    /// This phone may ring now. Never behind another app, where the notice does that, and never
    /// into another call.
    pub makes_sound: bool,
    pub buttons: Vec<Button>,
}

/// What became of the phone's sound, which only the app knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sound {
    /// The call has it.
    Began,
    /// Something else has it for now, such as a phone call.
    Interrupted,
    Returned,
    /// Something else keeps it.
    Ended,
}

/// Where the sound of a call can go. The app has its own number for each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    pub id: i32,
    pub name: String,
}

/// Someone in the call.
#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    /// Names their place in the call as long as they are in it.
    pub seat: String,
    pub name: String,
    /// They typed that name themselves, and nobody knows them here.
    pub is_guest: bool,
    pub is_self: bool,
    pub is_speaking: bool,
    pub is_muted: bool,
    /// What they do, in words, such as that they share their screen.
    pub detail: String,
}

impl Person {
    /// What a screen reader says for them. Who speaks isn't in it, because it would never be
    /// quiet then.
    pub fn spoken(&self) -> String {
        let guest = self.is_guest.then_some("guest");
        let detail = Some(self.detail.as_str()).filter(|detail| !detail.is_empty());
        let parts = [Some(self.name.as_str()), guest, detail];
        parts.into_iter().flatten().collect::<Vec<_>>().join(", ")
    }
}

/// One place on the stage. Without a picture, the app draws the person.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub tile: Tile,
    /// For [`Client::see`]. Nothing if there is no picture.
    pub picture: Option<TileKey>,
    pub name: String,
    /// It is large, and the others are small beside it.
    pub is_front: bool,
    pub is_pinned: bool,
    pub is_speaking: bool,
}

/// What stands on the screen while a call is being transcribed. Draw all of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Transcript {
    pub sentence: &'static str,
    /// What becomes of this person's own voice.
    pub own_voice: Option<&'static str>,
    /// Why nobody hears them yet.
    pub unheard: Option<&'static str>,
}

/// Something to answer before someone comes into a call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub text: String,
    /// What a yes does, and the words on its button.
    pub yes: (Act, &'static str),
    /// The words on the button for [`Act::Dismiss`].
    pub no: &'static str,
}

/// Everything that a phone shows of the call that someone is in, on its screen, in a notice of
/// the system, and in the line above other screens.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub account: u64,
    /// Another number for each call that they come into, also while nobody knows yet which one it
    /// is. A button outside of the app belongs to one of them, and what it says can come when the
    /// next one is there already.
    pub turn: u64,
    pub title: String,
    /// What is happening, such as that it connects again.
    pub state: Option<&'static str>,
    /// When it began, in Unix milliseconds.
    pub since: Option<i64>,
    pub people: Vec<Person>,
    pub stage: Vec<Shown>,
    pub is_muted: bool,
    pub is_deafened: bool,
    /// They are heard only while they hold a button, and could be heard now.
    pub holds: bool,
    /// They hold it.
    pub is_talking: bool,
    /// A poor connection has made their camera smaller or turned it off. It is in `state` too,
    /// and there are buttons for it.
    pub is_reduced: bool,
    /// Nothing if this app has none.
    pub camera: Option<Camera>,
    /// Whether there is a picture for a small window, this app can show one, and the workspace
    /// lets it.
    pub can_float: bool,
    /// Whether one's own screen is shared. Nothing if this app or this person can't.
    pub screen: Option<bool>,
    /// Something else has the sound. Nobody hears them, and what they chose stays.
    pub is_interrupted: bool,
    /// They want to be heard, and the system hasn't been asked for the microphone yet. It can
    /// only ask while the app is in front.
    pub wants_microphone: bool,
    /// Stands there as long as the call is being transcribed. Tell the client when it is drawn,
    /// with [`Client::notice_shown`]: nobody hears them before it has stood for a while.
    pub transcript: Option<Transcript>,
    /// Whether to move it here from another device, or to put others out of it.
    pub question: Option<Question>,
    /// Why the last one ended, or why nobody could join.
    pub ended: Option<String>,
    /// Someone is in a call. That stays so if they couldn't come into another one, whatever
    /// there is to say about that.
    pub goes_on: bool,
    pub outputs: Vec<Output>,
    pub output: Option<i32>,
}

impl Call {
    /// Whether someone is in it, or comes into it.
    pub fn is_on(&self) -> bool {
        self.goes_on || (self.question.is_none() && self.ended.is_none())
    }

    /// For the line above the other screens.
    pub fn line(&self) -> String {
        let how = match (self.state, self.is_interrupted, self.is_muted) {
            (Some(state), ..) => state,
            (_, true, _) => "Interrupted",
            (_, _, true) => "Muted",
            _ => "You’re in this call.",
        };
        // Whoever comes back to the app sees it at once, whatever else is happening.
        let shares = if self.screen == Some(true) {
            " Others see your screen."
        } else {
            ""
        };
        format!("{}.{shares} {how}", self.title)
    }

    /// Whether each button is where it was in `old`. The one that says "Unmute" now is still the
    /// same. Otherwise others came by themselves, such as those of a question: see
    /// [`Came`](crate::aim::Came).
    pub fn keeps_buttons(&self, old: &Self) -> bool {
        let kinds = |call: &Self| {
            let all = call.buttons().into_iter();
            all.map(|(act, _)| mem::discriminant(&act))
                .collect::<Vec<_>>()
        };
        kinds(self) == kinds(old)
    }

    /// The buttons, the most important first. The app may draw them as signs with these names.
    pub fn buttons(&self) -> Vec<(Act, &'static str)> {
        if let Some(question) = &self.question {
            return vec![question.yes.clone(), (Act::Dismiss, question.no)];
        }
        if self.ended.is_some() {
            return vec![(Act::Dismiss, "Close")];
        }
        let mute = if self.is_muted { "Unmute" } else { "Mute" };
        let deafen = if self.is_deafened {
            "Turn sound on"
        } else {
            "Turn sound off"
        };
        // The system doesn't always say when an interruption is over, and until then nobody hears
        // anything. So this comes first.
        let go_on = self.is_interrupted.then_some((Act::GoOn, "Go on"));
        // Its words stay while someone holds it, or an app would make a new one under the finger.
        let talk = self.holds && !self.is_interrupted;
        let talk = talk.then_some((Act::Talk(true), "Hold to talk"));
        let mut all: Vec<_> = go_on.into_iter().chain(talk).collect();
        all.extend([
            (Act::Mute(!self.is_muted), mute),
            (Act::Deafen(!self.is_deafened), deafen),
        ]);
        // Not before others could see it.
        let camera = self
            .camera
            .filter(|_| self.state.is_none() || self.since.is_some());
        all.extend(camera.into_iter().flat_map(Camera::buttons));
        if self.can_float {
            all.push((Act::Float, "Small window"));
        }
        let screen = self
            .screen
            .filter(|_| self.state.is_none() || self.since.is_some());
        all.extend(screen.map(own_screen::button));
        if self.is_reduced {
            all.push((Act::UndoReduction, "Undo"));
            all.push((Act::AcceptReduction, "Dismiss"));
        }
        all.push((Act::Leave, "Leave call"));
        all
    }
}

/// A call that somebody is on their way into, while they are still in another one or were just
/// now. What they want there may not reach the one that they leave.
pub(crate) struct Coming {
    account: u64,
    target: JoinTarget,
    /// The call that ends for it, if the server lets them into the new one.
    pub left: Option<CallId>,
    /// They want to be heard there, and to be seen.
    pub heard: bool,
    pub seen: bool,
}

impl Coming {
    fn leads_to(&self, call: &CallSnapshot) -> bool {
        self.left.as_ref() != Some(&call.id)
            && match &self.target {
                JoinTarget::Call(id) => *id == call.id,
                JoinTarget::Channel { channel, .. } => call.channel.as_ref() == Some(channel),
                // Its first guest starts the call, so nobody knows the ID yet.
                JoinTarget::Meeting { call: known, .. } => {
                    known.as_ref().is_none_or(|known| *known == call.id)
                }
            }
    }
}

/// The part of the client that is about calls.
#[derive(Default)]
pub(crate) struct Calling {
    pub calls: Option<Calls>,
    pub tuning: Tuning,
    pub seen: Seen,
    pub camera: Own,
    /// See [`Client::with_small_window`].
    pub can_float: bool,
    pub floats: bool,
    pub screen: OwnScreen,
    stage: Stage,
    /// The system's answer, once it was asked.
    pub microphone: Option<bool>,
    /// They want to be heard in this call, and have to be asked first.
    pub wants: Option<Place>,
    /// Where they were at the last look.
    place: Option<Place>,
    /// The app has drawn the sentences about the transcript. They can only be read while the app
    /// is in front.
    notice_drawn: bool,
    /// Why the last thing that they did went nowhere.
    unsent: Option<&'static str>,
    /// The call in which they hold the button of push-to-talk.
    talks: Option<CallId>,
    /// They want the sound back, and hear of it if that doesn't work.
    wants_sound: bool,
    /// What they have read about their camera, and don't want to undo.
    accepted: Option<Reduction>,
    /// Whom they don't want to hear, as long as the app runs, and of whom the engine knows it.
    hushed: BTreeSet<String>,
    told_hushed: BTreeSet<String>,
    /// The meeting that they joined last, by its account. Any other call takes its place.
    pub meeting: Option<(u64, Id)>,
    outputs: Vec<Output>,
    output: Option<i32>,
    pub coming: Option<Coming>,
    /// The account whose call comes after the one that is being left.
    next: Option<u64>,
    /// Whether this person was connected at the last look, and who else was there.
    heard: Option<BTreeSet<String>>,
    /// See [`Call::turn`], and which call that was at the last look.
    turn: u64,
    turned: Option<Which>,
}

/// The account of a call, and its ID as soon as the server has said it.
type Which = (u64, Option<CallId>);

/// Whether someone has come into another call since the last look.
fn is_another(before: Option<&Which>, now: Option<&Which>) -> bool {
    match (before, now) {
        (_, None) => false,
        // It got its ID.
        (Some((own, None)), Some((account, _))) => own != account,
        _ => before != now,
    }
}

/// Someone's place in a call. Whatever the system has to be asked for belongs to the one that they
/// had then: the next call can be there before the answer is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    which: Which,
    /// Nobody knows it while they are still on their way in.
    seat: Option<Generation>,
}

impl Place {
    fn of((account, view): &(u64, CallView)) -> Self {
        let own = view.participants.iter().find(|one| one.is_self);
        Self {
            which: (*account, view.call.as_ref().map(|call| call.id.clone())),
            seat: own.map(|own| own.row.generation),
        }
    }

    /// Whether they are still there, or have arrived where they were on their way to.
    pub fn is_still(&self, now: &Self) -> bool {
        let is_seat = self.seat.is_none() || now.seat.is_none() || self.seat == now.seat;
        !is_another(Some(&self.which), Some(&now.which)) && is_seat
    }
}

impl Calling {
    /// Where the person is now.
    pub fn place(&self) -> Option<Place> {
        let view = self.calls.as_ref()?.view()?;
        (view.1.phase != Phase::Idle).then(|| Place::of(&view))
    }
}

impl Client {
    /// The call that rings for someone here, the oldest one first. Ask after every call.
    pub fn ringing(&self) -> Option<Ringing> {
        let calls = self.calling.calls.as_ref()?;
        let mut all = calls.ringing(&self.accounts, self.now);
        all.sort_by_key(|(_, call)| call.started_at);
        let (number, call) = all.into_iter().next()?;
        let account = self.accounts.account(number)?;
        let caller = account.lists.called(&call.initiator);
        let channel = call.channel.as_ref();
        let channel = channel.and_then(|id| account.lists.channel(id));
        let place = channel.filter(|channel| channel.kind != ChannelKind::Dm);
        let place = place.map(|channel| account.lists.title(channel));
        let several = self.accounts.all().len() > 1;
        let workspace = several.then(|| account.name().to_owned());
        let place: Vec<String> = place.into_iter().chain(workspace).collect();
        let place = if place.is_empty() {
            "Calls you".to_owned()
        } else {
            place.join(" · ")
        };
        let is_in_call = self.is_in_call();
        let text = if is_in_call {
            format!("{place}\nAnswering ends the call that you’re in.")
        } else {
            place
        };
        let is_loud = calls.is_loud(number, &call.id, self.now);
        let answer = Action::Call(number, Act::Answer(call.id.clone()));
        let decline = Action::Call(number, Act::Decline(call.id.clone()));
        let face = self.face(number, &call.initiator);
        Some(Ringing {
            account: number,
            title: caller.to_owned(),
            text,
            face: face.unwrap_or_else(|| Face::new(&call.initiator, caller)),
            makes_sound: is_loud && self.is_shown && !is_in_call && self.may_ring(),
            buttons: vec![
                Button::main(answer, "Answer"),
                Button::danger(decline, "Decline"),
            ],
            call: call.id,
        })
    }

    /// Whether this call rings now for the person of this account.
    pub(crate) fn rings_for(&self, account: u64, call: &Id) -> bool {
        let calls = self.calling.calls.as_ref();
        let all = calls.map(|calls| calls.ringing(&self.accounts, self.now));
        let mut all = all.into_iter().flatten();
        all.any(|(number, own)| number == account && own.id == *call)
    }

    /// Whether the notice for this call has to be silent. While the app is in front, its card has
    /// the sound, and nothing rings into another call, wherever the app is. Nothing if the call
    /// doesn't ring, as far as is known.
    pub(crate) fn silences_ring(&self, call: &Id) -> Option<bool> {
        let calls = self.calling.calls.as_ref()?;
        let mut all = calls.ringing(&self.accounts, self.now).into_iter();
        all.find(|(_, own)| own.id == *call)?;
        Some(self.is_shown || self.is_in_call())
    }

    /// From the moment of joining, when the call takes the phone's sound.
    pub(crate) fn is_in_call(&self) -> bool {
        self.call().is_some_and(|own| own.is_on())
    }

    /// The same for the call of this channel.
    pub(crate) fn is_calling_from(&self, account: u64, channel: &Id) -> bool {
        let view = self.calling.calls.as_ref().and_then(Calls::view);
        let own = view.filter(|(number, _)| *number == account && self.is_in_call());
        own.is_some_and(|(number, view)| {
            let live = self.live(number, &view);
            live.is_some_and(|live| live.channel.as_ref() == Some(channel))
        })
    }

    /// Whether a call may be heard on this phone at all. Notices follow the same choices.
    fn may_ring(&self) -> bool {
        let Some(settings) = self.notice_settings() else {
            return true;
        };
        settings.sounds.has(Bell::Ring) && (settings.calls_ring || self.quiet_until().is_none())
    }

    /// Nobody says when the time of a call that rings is over.
    pub(crate) fn ringing_wake(&self) -> Option<u64> {
        let calls = self.calling.calls.as_ref()?;
        let rings = !calls.ringing(&self.accounts, self.now).is_empty();
        rings.then_some(self.now.ticks + 1_000)
    }

    fn answer_call(&mut self, account: u64, call: &Id) {
        self.enter_call(account, JoinTarget::Call(call.as_str().into()));
    }

    fn decline_call(&mut self, account: u64, call: &Id) {
        let now = self.now;
        self.forget_answer_to(account, call);
        if let Some(calls) = &mut self.calling.calls {
            let out = calls.decline(account, call, &mut self.accounts, now);
            self.owed.extend(out);
        }
    }

    /// Says who came and went since the last look, and that this person is connected.
    fn follow_seats(&mut self) {
        let view = self.calling.calls.as_ref().and_then(Calls::view);
        let Some((_, view)) = view.filter(|(_, view)| view.phase != Phase::Idle) else {
            self.calling.heard = None;
            return;
        };
        if view.phase != Phase::Connected {
            // It connects again, and then nobody has come anew.
            return;
        }
        let others = view.participants.iter().filter(|one| !one.is_self);
        let there: BTreeSet<String> = others.map(|one| one.row.identity.0.clone()).collect();
        let cue = match &self.calling.heard {
            None => Some(Cue::Connected),
            Some(before) if !there.is_subset(before) => Some(Cue::Joined),
            Some(before) if !before.is_subset(&there) => Some(Cue::Left),
            Some(_) => None,
        };
        self.calling.heard = Some(there);
        if let Some(cue) = cue {
            let sounds = self.notice_settings().map(|settings| settings.sounds);
            let sounds = sounds.unwrap_or_default();
            let is_on = match cue {
                Cue::Joined => sounds.joined,
                Cue::Left => sounds.left,
                Cue::Connected => sounds.connected,
            };
            if is_on && sounds.volume > 0 {
                self.hints.push(Hint::Cue(cue, sounds.volume));
            }
        }
    }

    /// Lets this app make calls. `client` names this installation, and stays the same between
    /// starts. Without `hosts`, there is no engine in this build, and whoever joins is told.
    /// `wake` is called in any thread, and leads to [`Client::calls_work`] soon.
    pub fn with_calls(
        &mut self,
        client: Id,
        hosts: Option<MakeHosts>,
        wake: impl Fn() + Send + Sync + 'static,
    ) {
        self.calling.calls = Some(Calls::new(client, hosts, wake));
    }

    /// The engine has something to do or to show.
    pub fn calls_work(&mut self, now: Now) -> Vec<Do> {
        let mut out = match &mut self.calling.calls {
            Some(calls) => calls.work(&mut self.accounts, now),
            None => vec![],
        };
        self.follow_place();
        self.look_at_stage();
        self.follow_talk();
        self.follow_seats();
        self.follow_hushed();
        self.follow_coming();
        self.follow_camera();
        self.follow_notice();
        self.settled(&mut out, now);
        out
    }

    /// What there is to show about the call that someone is in, or about the last one until
    /// they close that.
    pub fn call(&self) -> Option<Call> {
        let calling = &self.calling;
        let (number, view) = calling.calls.as_ref()?.view()?;
        let account = self.accounts.account(number)?;
        let snapshot = view.call.as_ref();
        let live = self.live(number, &view);
        let elsewhere = view.elsewhere.is_some().then(|| Question {
            text: words::ELSEWHERE.to_owned(),
            yes: (Act::TakeOver, "Move it here"),
            no: "Leave it there",
        });
        let in_use = match &view.refusal {
            Some(Refusal::InUse { count, .. }) => Some(Question {
                text: words::in_use(*count),
                yes: (Act::PutOut, "Start the meeting"),
                no: "Not now",
            }),
            _ => None,
        };
        // It is a question, and nothing has ended.
        let refusal = view.refusal.as_ref().filter(|_| in_use.is_none());
        let ended = refusal.map(words::refusal);
        let ended = ended.or_else(|| words::notice(&view));
        let ended = ended.or(calling.unsent).map(str::to_owned);
        let question = elsewhere.or(in_use);
        let goes_on = snapshot.is_some() && view.phase != Phase::Idle;
        if snapshot.is_none() && ended.is_none() && question.is_none() && view.phase == Phase::Idle
        {
            return None;
        }
        let reduced = words::reduced(&view);
        let reduced = reduced.filter(|_| calling.accepted != Some(view.reduction));
        // The engine knows it from the answer already. The stream can say it later.
        let channel = snapshot.and_then(|call| Id::new(call.channel.as_ref()?.0.as_str()));
        let stage = self.stage(account, &view);
        Some(Call {
            account: number,
            turn: calling.turn,
            title: match self.meeting_in(number, &view) {
                Some(meeting) => meeting.title.clone(),
                None => title(account, channel.as_ref()),
            },
            state: match view.phase {
                // What is wrong now comes first, because it passes.
                Phase::Connected => trouble(&view).or(reduced).or_else(|| {
                    let is_unrung = live.is_some_and(|live| live.unrung);
                    is_unrung.then_some(words::UNRUNG)
                }),
                phase => words::phase(phase),
            },
            since: live.map(|live| live.started_at),
            people: people(account, &view),
            can_float: calling.can_float && self.may_float() && main(&stage).is_some(),
            stage,
            is_muted: view.media.muted,
            is_deafened: view.media.deafened,
            holds: goes_on
                && calling.tuning.settings.push_to_talk
                && !view.media.muted
                && !view.media.deafened
                && !view.interrupted,
            is_talking: calling.talks.is_some(),
            is_reduced: goes_on && reduced.is_some(),
            camera: calling.camera.describe(&view),
            screen: calling.screen.describe(&view),
            is_interrupted: view.interrupted,
            wants_microphone: calling.wants.is_some(),
            transcript: view.transcription.as_ref().map(|_| Transcript {
                sentence: words::TRANSCRIBED,
                own_voice: words::own_voice(&view),
                unheard: words::unheard(&view),
            }),
            question,
            ended,
            goes_on,
            outputs: calling.outputs.clone(),
            output: calling.output,
        })
    }

    fn live(&self, number: u64, view: &CallView) -> Option<&Live> {
        let id = Id::new(view.call.as_ref()?.id.0.as_str())?;
        self.calling.calls.as_ref()?.of(number)?.find(&id)
    }

    fn look_at_stage(&mut self) {
        let Some((number, view)) = self.calling.calls.as_ref().and_then(Calls::view) else {
            self.calling.stage = Stage::default();
            return;
        };
        let me = self
            .accounts
            .account(number)
            .map(|own| own.kept.user.clone());
        let live = self.live(number, &view).cloned();
        if let (Some(live), Some(me)) = (live, me) {
            self.calling.stage.look(&live, &me);
        }
    }

    fn stage(&self, account: &Account, view: &CallView) -> Vec<Shown> {
        let stage = &self.calling.stage;
        let places = stage.places().iter().filter_map(|place| {
            let tile = &place.tile;
            let mut all = view.participants.iter();
            let person = all.find(|one| one.row.identity.0 == tile.identity)?;
            let source = match tile.kind {
                Kind::Person if person.row.media.camera => Some(Source::Camera),
                Kind::Person => None,
                Kind::Share => Some(Source::Share),
            };
            let name = name(account, person);
            Some(Shown {
                picture: source.map(|source| person.tile(source)),
                name: match tile.kind {
                    Kind::Person => name,
                    Kind::Share => format!("{name}’s screen"),
                },
                is_front: stage.front() == Some(tile),
                is_pinned: stage.is_pinned(tile),
                is_speaking: person.speaking && tile.kind == Kind::Person,
                tile: tile.clone(),
            })
        });
        places.collect()
    }

    /// Whether this person can call in a channel, and what the button says.
    pub(crate) fn call_button(&self, account: u64, channel: &Id) -> Option<Button> {
        let own = self.accounts.account(account)?;
        let found = own.lists.channel(channel)?;
        let can_call = matches!(
            found.kind,
            ChannelKind::Voice | ChannelKind::Dm | ChannelKind::GroupDm
        );
        let may = found.kind.is_direct() || found.permissions.has(Permission::Connect);
        if !can_call || !may {
            return None;
        }
        let calls = self.calling.calls.as_ref()?.of(account)?;
        // Whoever presses it on a server without calls is told why.
        let service = calls.service(&own.lists);
        if service == Service::Unknown {
            return None;
        }
        let is_live = calls
            .live()
            .any(|call| call.channel.as_ref() == Some(channel));
        let label = if is_live { "Join call" } else { "Call" };
        let act = way_in(found.kind, service, channel);
        Some(Button::other(Action::Call(account, act), label))
    }

    /// How many are in a call, for each channel that has one.
    pub(crate) fn in_calls(&self, account: u64) -> BTreeMap<Id, String> {
        let calls = self.calling.calls.as_ref();
        let live = calls.and_then(|calls| calls.of(account));
        let live = live.into_iter().flat_map(|calls| calls.live());
        let each = live.filter_map(|call| {
            let many = call.participants.len();
            let words = format!("{} in a call", words::people_in(many));
            let channel = call.channel.clone()?;
            (many > 0).then_some((channel, words))
        });
        each.collect()
    }

    pub(crate) fn order(&mut self, account: u64, command: Command) -> bool {
        let Some(calls) = &mut self.calling.calls else {
            return false;
        };
        let sent = calls.send(account, command, &self.accounts);
        self.calling.unsent = sent.err().map(words::unsent);
        sent.is_ok()
    }

    /// The same only for the call where someone is now. The engine can have gone on to the next
    /// one already, and drops it then.
    pub(crate) fn order_here(&mut self, account: u64, command: Command) -> bool {
        let place = self.calling.place();
        let call = place.filter(|place| place.which.0 == account);
        let command = match call.and_then(|place| place.which.1) {
            Some(call) => Command::In(call, Box::new(command)),
            None => command,
        };
        self.order(account, command)
    }

    /// The same for what the system has allowed in `asked`. False if they aren't there any more.
    pub(crate) fn order_in(&mut self, asked: &Place, command: Command) -> bool {
        let (account, call) = asked.which.clone();
        let is_there = match self.calling.place() {
            Some(now) => asked.is_still(&now),
            // The server asks whether to move the call here first. What they want there counts
            // once they have said yes to that.
            None => {
                let view = self.calling.calls.as_ref().and_then(Calls::view);
                call.is_none() && view.is_some_and(|(own, _)| own == account)
            }
        };
        if !is_there {
            return false;
        }
        match call {
            Some(call) => self.order(account, Command::In(call, Box::new(command))),
            // They were on their way into it.
            None => self.order_here(account, command),
        }
    }

    /// Another call begins with the front camera, and without a wish from the last one. Not
    /// before it is there: until then the last one goes on, and its people would see the other
    /// side of the phone.
    pub(crate) fn follow_place(&mut self) {
        let Some(now) = self.calling.place() else {
            // What they wanted ends in `check_call`.
            self.calling.place = None;
            return;
        };
        let before = self.calling.place.replace(now.clone());
        if before.as_ref().is_some_and(|before| before.is_still(&now)) {
            return;
        }
        let is_over = |asked: &mut Place| !asked.is_still(&now);
        self.calling.wants.take_if(is_over);
        self.calling.camera.moved(before.is_some(), &now);
        self.calling.screen.moved(&now);
        self.follow_tuning();
    }

    /// Somebody signs out there. Nobody could hang up any more.
    pub(crate) fn leave_call(&mut self, account: u64) {
        let view = self.calling.calls.as_ref().and_then(Calls::view);
        if view.is_some_and(|(number, _)| number == account) {
            self.do_in_call(account, &Act::Leave);
        }
    }

    pub(crate) fn do_in_call(&mut self, account: u64, act: &Act) {
        self.follow_place();
        match act {
            Act::Look(channel) => {
                self.panes.push(account, Pane::Before(channel.clone()));
            }
            Act::Join(channel) => self.join_call(account, channel),
            Act::Answer(call) => self.answer_call(account, call),
            Act::Decline(call) => self.decline_call(account, call),
            Act::JoinMuted(on) => self.join_muted(*on),
            Act::Camera(on) => self.turn_camera(account, *on),
            Act::TurnAround => self.turn_around(),
            Act::Share(on) => self.share_screen(account, *on),
            Act::Reveal => self.reveal(account),
            Act::Float => self.hints.push(Hint::Float),
            Act::Mute(true) => {
                self.fall_silent();
                self.order(account, Command::Mute(true));
            }
            Act::Mute(false) => self.speak(account),
            Act::Deafen(deafened) => {
                // Whoever hears nothing isn't heard either.
                if *deafened {
                    self.fall_silent();
                }
                self.hold_to_talk(false);
                self.order(account, Command::Deafen(*deafened));
            }
            Act::Talk(on) => self.hold_to_talk(*on),
            Act::UndoReduction => {
                self.order(account, Command::UndoReduction);
            }
            Act::AcceptReduction => {
                let view = self.calling.calls.as_ref().and_then(Calls::view);
                self.calling.accepted = view.map(|(_, view)| view.reduction);
            }
            Act::Adjust => {
                self.panes.push(account, Pane::Adjust);
            }
            Act::Hear(user, on) => self.hear_person(account, user, *on),
            Act::PushToTalk(on) => self.push_to_talk(*on),
            Act::Quality(size) => self.choose_quality(*size),
            Act::JoinSeen(on) => self.join_seen(*on),
            Act::Mirror(on) => self.mirror(*on),
            Act::Leave => {
                self.calling.wants = None;
                self.calling.coming = None;
                self.calling.camera.forget();
                self.calling.screen.forget();
                self.order(account, Command::Leave);
                self.close_call(account);
            }
            Act::TakeOver => {
                self.forget_answer();
                self.order(account, Command::TakeOver);
            }
            Act::PutOut => self.put_out(account),
            Act::Dismiss => {
                if self.calling.unsent.take().is_none() {
                    self.order(account, Command::Dismiss);
                }
                self.calling.coming = None;
                if self.call().is_some_and(|call| call.goes_on) {
                    // They stay in the one that they were in.
                    self.calling.meeting = None;
                } else {
                    self.close_call(account);
                }
            }
            Act::Pin(tile) => self.calling.stage.pin(tile),
            Act::GoOn => {
                self.calling.wants_sound = true;
                self.hints.push(Hint::TakeSound);
            }
        }
    }

    /// Whether this server has calls. Nothing if this app can't make any.
    pub(crate) fn call_service(&self, account: u64) -> Option<Service> {
        let own = self.accounts.account(account)?;
        let calls = self.calling.calls.as_ref()?.of(account)?;
        Some(calls.service(&own.lists))
    }

    fn join_call(&mut self, account: u64, channel: &Id) {
        if let Some(Service::Off(off)) = self.call_service(account) {
            self.tell(off.sentence());
            return;
        }
        let target = JoinTarget::Channel {
            channel: channel.as_str().into(),
            kind: CallKind::Voice,
            ring: None,
        };
        self.enter_call(account, target);
    }

    /// Says yes for the people whom the question named, and for nobody who came later.
    fn put_out(&mut self, account: u64) {
        let view = self.calling.calls.as_ref().and_then(Calls::view);
        let view = view.filter(|(number, _)| *number == account);
        if let Some(Refusal::InUse { again, .. }) = view.and_then(|(_, view)| view.refusal) {
            self.enter_call(account, again);
        }
    }

    pub(crate) fn enter_call(&mut self, account: u64, target: JoinTarget) {
        let meeting = match &target {
            JoinTarget::Meeting { meeting, .. } => Id::new(meeting.0.as_str()),
            JoinTarget::Channel { .. } | JoinTarget::Call(_) => None,
        };
        self.forget_answer();
        // Whatever the system still asks is for the call before.
        self.calling.wants = None;
        self.calling.screen.forget();
        // That one goes on until the new one has let them in, and its people go on seeing what
        // they see now. `follow_place` turns the camera around after that.
        if self
            .calling
            .place()
            .is_some_and(|own| own.which.1.is_some())
        {
            self.calling.camera.forget_wish();
        } else {
            self.calling.camera.forget();
        }
        let joins_muted = self.calling.tuning.settings.join_muted;
        let joins_seen = self.calling.tuning.joins_seen && self.calling.camera.is_there();
        let settings = self.engine_settings();
        let Some(calls) = &mut self.calling.calls else {
            return;
        };
        let own = calls.view();
        let own = own.filter(|(_, view)| view.phase != Phase::Idle);
        let is_switch = own.as_ref().is_some_and(|(number, _)| *number != account);
        let is_free = own.is_none();
        let left = own.and_then(|(_, view)| Some(view.call.as_ref()?.id.clone()));
        calls.set_settings(settings);
        let sent = calls.switch(account, target.clone(), &self.accounts);
        self.calling.unsent = sent.err().map(words::unsent);
        if sent.is_ok() {
            self.calling.next = is_switch.then_some(account);
            self.calling.meeting = meeting.map(|meeting| (account, meeting));
            // The way in is behind them.
            self.panes
                .cut_in(&account, |pane| matches!(pane, Pane::Before(_)));
            self.panes.push(account, Pane::Call(account));
            // On the way into one call and then into a meeting without one yet, nobody could tell
            // the two apart. Then they come in quiet.
            let is_unknown = matches!(target, JoinTarget::Meeting { call: None, .. });
            let is_certain = is_free || left.is_some() || !is_unknown;
            self.calling.coming = Some(Coming {
                account,
                target,
                left,
                // The call that they are in would hear them, as long as it isn't over.
                heard: !joins_muted && !is_free && is_certain,
                seen: joins_seen && is_certain,
            });
            if !joins_muted && is_free {
                self.speak(account);
            }
        } else if let Some(why) = self.calling.unsent.take() {
            self.tell(why);
        }
    }

    /// Whoever has just come in is heard and seen as they have chosen, and not a moment before.
    fn follow_coming(&mut self) {
        let Some(coming) = &mut self.calling.coming else {
            return;
        };
        let account = coming.account;
        let view = self.calling.calls.as_ref().and_then(Calls::view);
        let is_in = view.is_some_and(|(number, view)| {
            let call = view.call.as_ref();
            number == account
                && view.phase == Phase::Connected
                && call.is_some_and(|call| coming.leads_to(call))
        });
        if !is_in {
            return;
        }
        if std::mem::take(&mut coming.heard) {
            self.speak(account);
        }
        // A phone shows one question at a time, and the one for the microphone came first.
        let waits = self.calling.wants.is_some() || !self.is_shown;
        let seen = |coming: &Coming| coming.seen;
        if self.calling.coming.as_ref().is_some_and(seen) && waits {
            return;
        }
        if self.calling.coming.take().is_some_and(|coming| coming.seen) {
            self.turn_camera(account, true);
        }
    }

    /// They don't want to be heard any more. Nothing that they wanted before may change that
    /// later: no late answer about the microphone, no call that they are on their way into, and
    /// no finger that is still on the button.
    fn fall_silent(&mut self) {
        self.calling.wants = None;
        if let Some(coming) = &mut self.calling.coming {
            coming.heard = false;
        }
        self.hold_to_talk(false);
    }

    /// Someone wants to be heard.
    fn speak(&mut self, account: u64) {
        match self.calling.microphone {
            Some(true) => {
                self.order_here(account, Command::Mute(false));
            }
            // They can have changed their mind in the settings, so the app looks again.
            Some(false) | None => {
                self.calling.wants = self.calling.place();
                self.hints.push(Hint::Microphone);
            }
        }
    }

    /// The button of push-to-talk went down or up.
    pub(crate) fn hold_to_talk(&mut self, on: bool) {
        if self.calling.talks.is_some() == on {
            return;
        }
        let view = self.calling.calls.as_ref().and_then(Calls::view);
        let view = view.filter(|(_, view)| view.phase != Phase::Idle);
        // Whoever lets go is quiet, whatever has become of the call or of the choice.
        let may = on && self.calling.tuning.settings.push_to_talk;
        let call = view.as_ref().and_then(|(_, view)| view.call.as_ref());
        self.calling.talks = call.filter(|_| may).map(|call| call.id.clone());
        if let Some((account, _)) = view {
            self.order(account, Command::Talk(self.calling.talks.is_some()));
        }
    }

    /// The button is let go with the call that it was held in, and as soon as nobody could be
    /// heard by holding it. The server can decide both, and then no finger tells it.
    fn follow_talk(&mut self) {
        let Some(held) = &self.calling.talks else {
            return;
        };
        let view = self.calling.calls.as_ref().and_then(Calls::view);
        let is_heard = view.is_some_and(|(_, view)| {
            let is_silent = view.media.muted || view.media.deafened || view.interrupted;
            let is_there = view.call.as_ref().is_some_and(|call| call.id == *held);
            view.phase != Phase::Idle && is_there && !is_silent
        });
        if !is_heard {
            self.hold_to_talk(false);
        }
    }

    /// Whether this person alone hears someone. The others go on hearing them.
    fn hear_person(&mut self, account: u64, user: &str, on: bool) {
        if on {
            self.calling.hushed.remove(user);
            self.calling.told_hushed.remove(user);
            self.order(account, Command::Volume(user.into(), 1.));
        } else {
            self.calling.hushed.insert(user.to_owned());
            self.follow_hushed();
        }
    }

    /// Tells the engine of this call whom they don't want to hear, also of those who come later.
    fn follow_hushed(&mut self) {
        let view = self.calling.calls.as_ref().and_then(Calls::view);
        let Some((account, view)) = view.filter(|(_, view)| view.phase != Phase::Idle) else {
            // The next call can have another engine.
            self.calling.told_hushed.clear();
            return;
        };
        let others = view.participants.iter().filter(|one| !one.is_self);
        let others = others.map(|one| one.row.user.0.clone());
        let calling = &self.calling;
        let is_new =
            |user: &String| calling.hushed.contains(user) && !calling.told_hushed.contains(user);
        let new: Vec<String> = others.filter(is_new).collect();
        for user in new {
            self.order(account, Command::Volume(user.as_str().into(), 0.));
            self.calling.told_hushed.insert(user);
        }
    }

    /// Whom they hear in this call, and what else can be changed in it.
    pub(crate) fn adjust_view(&mut self, account: u64, notice: Option<String>) -> Option<View> {
        let (number, view) = self.calling.calls.as_ref()?.view()?;
        let own = self
            .accounts
            .account(account)
            .filter(|_| number == account)?;
        let mut list = List::new(own, &mut self.numbers, "adjust".into());
        list.heading("Who you hear");
        let others = view.participants.iter().filter(|one| !one.is_self);
        let mut is_alone = true;
        for person in others {
            is_alone = false;
            let user = &person.row.user.0;
            let is_heard = !self.calling.hushed.contains(user);
            let turn = Action::Call(account, Act::Hear(user.clone(), !is_heard));
            let detail = if is_heard {
                ""
            } else {
                "Only you don’t hear them"
            };
            let row = list.tap(
                &format!("hear {user}"),
                name(own, person),
                detail,
                turn,
                "Change",
            );
            row.check = Some(is_heard);
            row.sign = Sign::Switch;
        }
        if is_alone {
            list.row("alone", "Nobody else is here", "");
        }
        self.calling.choices(account, &mut list);
        Some(View {
            shape: Shape {
                title: "Sound and people".into(),
                goes_back: true,
                is_list: true,
                ..Shape::default()
            },
            status: notice,
            busy: false,
            rows: list.rows,
        })
    }

    /// The system's answer to [`Hint::Microphone`], or what it already knows.
    pub fn microphone(&mut self, allowed: bool, now: Now) -> Vec<Do> {
        self.calling.microphone = Some(allowed);
        self.follow_place();
        if let Some(asked) = self.calling.wants.take() {
            if allowed {
                self.order_in(&asked, Command::Mute(false));
            } else {
                self.tell(NO_MICROPHONE);
            }
        }
        self.calls_work(now)
    }

    /// Whether a call waits for its sound. A system may never say that an interruption is over, so
    /// whoever looks at the app gets it back if that is possible. An app that notices more than
    /// [`Client::shown`] can call it too.
    pub fn take_sound_back(&mut self) {
        let is_wanted = |hint: &Hint| *hint == Hint::TakeSound;
        let waits = self.call().is_some_and(|call| call.is_interrupted);
        if waits && !self.hints.iter().any(is_wanted) {
            self.hints.push(Hint::TakeSound);
        }
    }

    pub fn call_sound(&mut self, sound: Sound, now: Now) -> Vec<Do> {
        if std::mem::take(&mut self.calling.wants_sound) && sound == Sound::Interrupted {
            self.tell(STILL_TAKEN);
        }
        let account = self.calling.calls.as_ref().and_then(Calls::view);
        if let Some((account, _)) = account {
            match sound {
                // Always, because the engine can still be the one of an earlier call.
                Sound::Began | Sound::Returned => {
                    self.order(account, Command::Interrupted(false));
                }
                Sound::Interrupted => {
                    self.order(account, Command::Interrupted(true));
                }
                Sound::Ended => {
                    self.calling.coming = None;
                    self.order(account, Command::Leave);
                    self.close_call(account);
                    self.tell(TAKEN);
                }
            }
        }
        self.calls_work(now)
    }

    /// Where the sound can go, and where it goes now. For an app that offers the choice itself.
    pub fn outputs(&mut self, outputs: Vec<Output>, current: Option<i32>) {
        (self.calling.outputs, self.calling.output) = (outputs, current);
    }

    /// The sentences about the transcript are on the screen now, all of them, or aren't any more.
    /// Whether the app is in front is known already.
    pub fn notice_shown(&mut self, shown: bool) {
        self.calling.notice_drawn = shown;
        self.follow_notice();
    }

    /// Tells the engine whether someone can read the sentences. Another transcript can begin
    /// while the same words stand there, and the app has nothing new to draw then.
    pub(crate) fn follow_notice(&mut self) {
        let Some((account, view)) = self.calling.calls.as_ref().and_then(Calls::view) else {
            self.calling.notice_drawn = false;
            return;
        };
        let Some(about) = view.transcription else {
            self.calling.notice_drawn = false;
            return;
        };
        let can_read = self.calling.notice_drawn && self.is_shown;
        let changes = match about.notice {
            TranscriptNotice::Missing => can_read,
            TranscriptNotice::Showing => !can_read,
            // It stood for long enough, which nothing takes back.
            TranscriptNotice::Stood => false,
        };
        if changes {
            self.order(account, Command::NoticeShown(about.transcript, can_read));
        }
    }

    /// For pictures and levels, which move too often to be described.
    pub fn engine(&self) -> Option<&Engine> {
        self.calling.calls.as_ref()?.engine()
    }

    fn close_call(&mut self, account: u64) {
        self.panes.cut(|pane| *pane == Pane::Call(account));
    }

    /// The screen of the call. The app draws it from [`Client::call`].
    pub(crate) fn call_view(&self, notice: Option<String>) -> View {
        let call = self.call();
        let is_on = call.as_ref().is_some_and(Call::is_on);
        let adjust = call.as_ref().filter(|_| is_on).map(|call| {
            let adjust = Action::Call(call.account, Act::Adjust);
            Button::other(adjust, "Sound and people")
        });
        let title = call.map_or_else(|| "Call".into(), |call| call.title);
        View {
            shape: Shape {
                title,
                // It stands in the bar above the call.
                buttons: adjust.into_iter().collect(),
                goes_back: true,
                call: true,
                ..Shape::default()
            },
            status: notice,
            busy: false,
            rows: vec![],
        }
    }

    /// Closes the screen of a call that is over and has nothing more to say.
    pub(crate) fn check_call(&mut self) {
        let call = self.call();
        let is_on = call.as_ref().is_some_and(Call::is_on);
        let on = call.map(|call| call.account);
        let view = self.calling.calls.as_ref().and_then(Calls::view);
        let which = view.map(|(number, view)| (number, view.call.map(|call| call.id)));
        let own = which.as_ref().map(|(number, _)| *number);
        let which = which.filter(|_| is_on);
        if is_another(self.calling.turned.as_ref(), which.as_ref()) {
            self.calling.turn += 1;
        }
        self.calling.turned = which;
        self.calling
            .next
            .take_if(|next| own.is_none() || own == Some(*next));
        let next = self.calling.next;
        self.panes
            .cut(|pane| matches!(pane, Pane::Call(own) if Some(*own) != on && Some(*own) != next));
        if on.is_none() {
            // The call of the other account is still on its way.
            if next.is_none() {
                self.calling.coming = None;
            }
            self.calling.wants = None;
            self.calling.camera.forget();
            self.calling.screen.forget();
            self.calling.accepted = None;
            self.hold_to_talk(false);
            self.panes
                .cut(|pane| matches!(pane, Pane::Reveal | Pane::Adjust));
        }
    }
}

/// What a call is called: its channel or conversation.
fn title(account: &Account, channel: Option<&Id>) -> String {
    let found = channel.and_then(|id| account.lists.channel(id));
    found.map_or_else(|| "Call".into(), |found| account.lists.title(found))
}

fn name(account: &Account, person: &ParticipantView) -> String {
    match (&person.row.guest, Id::new(person.row.user.0.as_str())) {
        (Some(guest), _) => guest.clone(),
        (None, Some(user)) => account.lists.called(&user).to_owned(),
        (None, None) => "…".into(),
    }
}

/// What someone in a call does, in words: whether they share their screen, have their camera on,
/// are muted by a moderator or by themselves, and hear nobody.
pub(crate) fn doing([shares, camera, silenced, muted, deafened]: [bool; 5]) -> String {
    let does = [
        (shares, "shares a screen"),
        (camera, "camera on"),
        (silenced, "muted by a moderator"),
        (muted && !silenced, "muted"),
        (deafened, "can’t hear"),
    ];
    let does = does.into_iter().filter(|(is_so, _)| *is_so);
    does.map(|(_, words)| words).collect::<Vec<_>>().join(", ")
}

fn people(account: &Account, view: &CallView) -> Vec<Person> {
    let sharer = view.call.as_ref().and_then(|call| call.sharer.as_ref());
    let each = view.participants.iter().map(|person| {
        let row = &person.row;
        Person {
            seat: row.identity.0.clone(),
            name: name(account, person),
            is_guest: row.guest.is_some(),
            is_self: person.is_self,
            is_speaking: person.speaking,
            is_muted: row.media.muted || row.silenced,
            detail: doing([
                sharer == Some(&row.user),
                row.media.camera,
                row.silenced,
                row.media.muted,
                row.media.deafened,
            ]),
        }
    });
    each.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_call_has_a_number_of_its_own() {
        let call = |account, name: Option<&str>| (account, name.map(|name| CallId(name.into())));
        let turns =
            |before: Option<Which>, now: Option<Which>| is_another(before.as_ref(), now.as_ref());
        assert!(turns(None, Some(call(1, None))));
        // Nobody knows which one it is at first.
        assert!(!turns(Some(call(1, None)), Some(call(1, Some("a")))));
        assert!(!turns(Some(call(1, Some("a"))), Some(call(1, Some("a")))));
        assert!(turns(Some(call(1, Some("a"))), Some(call(1, Some("b")))));
        assert!(turns(Some(call(1, Some("a"))), Some(call(1, None))));
        assert!(turns(Some(call(1, None)), Some(call(2, Some("a")))));
        // The end of one isn't the next one yet.
        assert!(!turns(Some(call(1, Some("a"))), None));
        assert!(turns(None, Some(call(1, Some("a")))));
    }
}
