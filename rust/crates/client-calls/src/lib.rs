//! Being in a call, without a network, a clock or a renderer. See the README.
//!
//! Times are milliseconds on the caller's own steady clock.
use aulora_api::{
    Id,
    calls::{
        Call, CallChange, CallKind, CallStatus, Calls, EndedBecause, Entry, Granted, Media,
        PutOutBecause, RING_MS, Rights,
    },
    meetings::{Claim, MeetingEntry},
    transcripts::NOTICE_MS,
};
use std::collections::BTreeMap;

mod answer;
pub mod devices;
pub mod focus;
pub mod guest;
pub mod invite;
pub mod moderate;
pub mod network;
pub mod scribe;
mod service;
pub mod stage;
pub mod transcript;
pub use answer::{asked, entry, granted, meeting_entry};
pub use service::{Off, Service, stopped};

/// How long before a call with one person in it ends the warning shows.
pub const ALONE_WARNING_MS: u64 = 60_000;
/// How often to report a connection while the server can't reach LiveKit.
pub const REPORT_MS: u64 = 60_000;
/// For as long as [`Call::unrung`] is true.
pub const UNRUNG: &str = "This call rings nobody, because you have called very often. People can \
    still join. In a minute, your calls ring again.";
/// A connection that held this long was good, whatever happens to it later.
const GOOD_MS: u64 = 30_000;
/// The list of calls can be older than an answer. After this it isn't.
const UNSEEN_MS: u64 = 5_000;
const PAUSES_MS: [u64; 4] = [1_000, 3_000, 8_000, 8_000];

/// Names one connection. A new one gets a higher number.
pub type Line = u32;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// The call of a voice channel or conversation, which starts if there is none.
    Channel {
        id: Id,
        kind: CallKind,
    },
    Call(Id),
    /// A planned meeting, and the call that [`Meeting::call`] names now. The first
    /// one who joins starts it.
    ///
    /// [`Meeting::call`]: aulora_api::meetings::Meeting::call
    Meeting {
        meeting: Id,
        call: Option<Id>,
    },
}

impl Target {
    fn reaches(&self, call: &Call) -> bool {
        match self {
            Self::Channel { id, .. } => call.channel.as_ref() == Some(id),
            Self::Call(id) => *id == call.id,
            Self::Meeting { call: known, .. } => known.as_ref() == Some(&call.id),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    /// Ask for a seat, and give the answer to [`Session::entered`].
    Enter {
        ask: u32,
        target: Target,
        takeover: bool,
    },
    /// The same for a [`Target::Meeting`]. The answer goes to
    /// [`Session::entered_meeting`].
    EnterMeeting {
        ask: u32,
        meeting: Id,
        takeover: bool,
        /// The person agreed that others are put out.
        claim: Option<Claim>,
    },
    /// Connect to the call's present room. Each attempt needs its own grant.
    Connect(Line),
    Disconnect(Line),
    /// The identities that may be heard and seen. Nobody else ever is.
    Allow {
        line: Line,
        identities: Vec<String>,
    },
    /// Send no sound for now, or send it again.
    Hold(bool),
    StopCamera,
    StopShare,
    SetMedia {
        call: Id,
        generation: i64,
        media: Media,
    },
    Leave {
        call: Id,
        generation: i64,
    },
    Decline(Id),
    Stay {
        call: Id,
        generation: i64,
    },
    Report {
        call: Id,
        generation: i64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Connecting,
    Up,
    /// It worked, and is being repaired.
    Lost,
}

/// Why the person isn't in a call, if they didn't choose that.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Notice {
    Full,
    Ended,
    /// There are no calls here now. [`Off`] says why.
    Off,
    /// The server stopped all calls while this one was running: see [`stopped`].
    Stopped,
    Alone {
        after_seconds: Option<i64>,
    },
    /// The way to the call was gone for too long.
    Lost,
    /// Joined on another device.
    TakenOver,
    /// Put out by somebody. `ask` can let them in again, and can be empty.
    Removed {
        ask: Vec<Id>,
    },
    /// An invite-only meeting began there.
    Meeting {
        ask: Vec<Id>,
    },
    /// The seat is gone and nobody has said why.
    Gone,
    /// The meeting opens later. One can wait at its door.
    NotOpen {
        opens_at: i64,
    },
    /// A host has to let them in. One can ask at the door of the meeting.
    MustAsk,
    /// Another meeting is using the channel.
    Occupied,
}

/// Something to ask the person first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Question {
    /// Another device is in this call. Move it here?
    Elsewhere { call: Id, channel: Option<Id> },
    /// Leave the present call for another one?
    Switch,
    /// People who aren't invited to the meeting are in the call of its channel. Put
    /// them out?
    InUse {
        claim: Claim,
        /// With guests.
        count: i64,
        /// The members among them.
        people: Vec<Id>,
    },
}

/// What the server was asked for, or will be after a yes.
#[derive(Clone)]
struct Asking {
    ask: u32,
    target: Target,
    takeover: bool,
}

struct Known {
    call: Call,
    ring_until: u64,
    /// The person doesn't want to hear it.
    quiet: bool,
    /// When it ended, if we were told of that.
    ended_at: Option<u64>,
    /// It ended because the server has no calls any more.
    stopped: bool,
}

struct Seat {
    call: Id,
    generation: i64,
    room: i64,
    line: Line,
    /// Goes once the new one works.
    old: Option<Line>,
    link: Link,
    /// When the present line began to work.
    good_since: Option<u64>,
    failures: usize,
    again_at: Option<u64>,
    allowed: Vec<String>,
    alone_at: Option<u64>,
    reported_at: Option<u64>,
    /// The server has shown our share, so another one ends it.
    share_seen: bool,
    transcript: Option<Id>,
    held_until: Option<u64>,
    unseen_since: Option<u64>,
}

pub struct Session {
    me: Id,
    client: Id,
    /// `None` until the server has said it.
    available: Option<bool>,
    calls: BTreeMap<Id, Known>,
    seat: Option<Seat>,
    lines: Line,
    asks: u32,
    asking: Option<Asking>,
    question: Option<(Question, Asking)>,
    notice: Option<(Option<Id>, Notice)>,
    /// What the person wants to send. It outlives the call.
    media: Media,
}

impl Session {
    /// `client` is this tab or installation.
    #[must_use]
    pub fn new(me: Id, client: Id) -> Self {
        Self {
            me,
            client,
            available: None,
            calls: BTreeMap::new(),
            seat: None,
            lines: 0,
            asks: 0,
            asking: None,
            question: None,
            notice: None,
            media: Media::default(),
        }
    }

    /// The account that this is about.
    #[must_use]
    pub fn me(&self) -> &Id {
        &self.me
    }

    #[must_use]
    pub fn client(&self) -> Id {
        self.client.clone()
    }

    // What the person sees.

    /// Whether there are calls now. `switched_on` is `voice_enabled` of the
    /// workspace, and `None` until that is known.
    #[must_use]
    pub fn service(&self, switched_on: Option<bool>) -> Service {
        Service::of(self.available, switched_on)
    }

    /// Whether this call ended because the server has no calls any more.
    #[must_use]
    pub fn was_stopped(&self, call: &Id) -> bool {
        self.calls.get(call).is_some_and(|known| known.stopped)
    }

    /// The call that this client is in, its newest state.
    #[must_use]
    pub fn call(&self) -> Option<&Call> {
        Some(&self.calls.get(&self.seat.as_ref()?.call)?.call)
    }

    #[must_use]
    pub fn link(&self) -> Option<Link> {
        self.seat.as_ref().map(|seat| seat.link)
    }

    /// The line that counts now, and which call and seat it is for.
    #[must_use]
    pub fn line(&self) -> Option<(Line, Id, i64)> {
        let seat = self.seat.as_ref()?;
        Some((seat.line, seat.call.clone(), seat.generation))
    }

    #[must_use]
    pub fn is_joining(&self) -> bool {
        self.asking.is_some()
    }

    #[must_use]
    pub fn question(&self) -> Option<&Question> {
        self.question.as_ref().map(|(question, _)| question)
    }

    #[must_use]
    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref().map(|(_, notice)| notice)
    }

    /// The call that the notice is about.
    #[must_use]
    pub fn left(&self) -> Option<&Id> {
        self.notice.as_ref()?.0.as_ref()
    }

    #[must_use]
    pub fn media(&self) -> Media {
        self.media
    }

    /// Whether the microphone sends nothing, for any reason.
    #[must_use]
    pub fn is_quiet(&self) -> bool {
        let held = self
            .seat
            .as_ref()
            .is_some_and(|seat| seat.held_until.is_some());
        self.media.muted || self.media.deafened || held
    }

    /// Whether the others hear this person now, if they say something. Only then may
    /// their voice go into a transcript.
    #[must_use]
    pub fn is_heard(&self) -> bool {
        let speaks = self.rights().speak && !self.is_silenced() && !self.is_quiet();
        speaks && self.link() == Some(Link::Up)
    }

    /// The transcript that is being written of this call.
    #[must_use]
    pub fn transcript(&self) -> Option<&Id> {
        self.call()?.transcript.as_ref()
    }

    /// A moderator took the microphone away.
    #[must_use]
    pub fn is_silenced(&self) -> bool {
        self.own_row().is_some_and(|row| row.silenced)
    }

    #[must_use]
    pub fn rights(&self) -> Rights {
        self.own_row()
            .and_then(|row| row.rights)
            .unwrap_or_default()
    }

    fn own_row(&self) -> Option<&aulora_api::calls::Participant> {
        self.call()?
            .participants
            .iter()
            .find(|row| row.user == self.me)
    }

    /// Every live call that this account may see.
    pub fn live(&self) -> impl Iterator<Item = &Call> {
        self.calls
            .values()
            .map(|known| &known.call)
            .filter(|call| call.status != CallStatus::Ended)
    }

    #[must_use]
    pub fn of_channel(&self, channel: &Id) -> Option<&Call> {
        self.live()
            .find(|call| call.channel.as_ref() == Some(channel))
    }

    /// One call, also a short while after its end.
    #[must_use]
    pub fn find(&self, call: &Id) -> Option<&Call> {
        self.calls.get(call).map(|known| &known.call)
    }

    /// Who rings now.
    pub fn incoming(&self, now: u64) -> impl Iterator<Item = &Call> {
        self.calls
            .values()
            .filter(move |known| {
                self.available != Some(false)
                    && known.call.status == CallStatus::Ringing
                    && known.call.ringing.contains(&self.me)
                    && !known.quiet
                    && now < known.ring_until
                    && !self
                        .asking
                        .as_ref()
                        .is_some_and(|asking| asking.target.reaches(&known.call))
            })
            .map(|known| &known.call)
    }

    /// Milliseconds until a call with nobody else in it ends, once that is near.
    #[must_use]
    pub fn alone_left(&self, now: u64) -> Option<u64> {
        let left = self.seat.as_ref()?.alone_at?.saturating_sub(now);
        (left <= ALONE_WARNING_MS).then_some(left)
    }

    // What the person does.

    pub fn join(&mut self, target: Target) -> Vec<Effect> {
        let same = |asking: &Asking| asking.target == target;
        if self.asking.as_ref().is_some_and(same)
            || self.call().is_some_and(|call| target.reaches(call))
        {
            return vec![];
        }
        self.notice = None;
        if self.seat.is_some() {
            self.question = Some((Question::Switch, self.later(target)));
            return vec![];
        }
        if let Some(question) = self.elsewhere() {
            self.question = Some((question, self.later(target)));
            return vec![];
        }
        self.ask(self.later(target), None)
    }

    /// The live call that another client of this account is in.
    fn elsewhere(&self) -> Option<Question> {
        self.live().find_map(|call| {
            let row = call.participants.iter().find(|row| row.user == self.me)?;
            let other = row
                .client
                .as_ref()
                .is_some_and(|client| *client != self.client);
            other.then(|| Question::Elsewhere {
                call: call.id.clone(),
                channel: call.channel.clone(),
            })
        })
    }

    fn later(&self, target: Target) -> Asking {
        Asking {
            ask: self.asks,
            target,
            takeover: false,
        }
    }

    fn ask(&mut self, asking: Asking, claim: Option<Claim>) -> Vec<Effect> {
        self.question = None;
        self.asks += 1;
        let ask = self.asks;
        let asking = Asking { ask, ..asking };
        let (target, takeover) = (asking.target.clone(), asking.takeover);
        self.asking = Some(asking);
        vec![match target {
            Target::Meeting { meeting, .. } => Effect::EnterMeeting {
                ask,
                meeting,
                takeover,
                claim,
            },
            target => Effect::Enter {
                ask,
                target,
                takeover,
            },
        }]
    }

    /// Yes to the [`Question`].
    pub fn agree(&mut self) -> Vec<Effect> {
        match self.question.take() {
            Some((Question::Switch, asking)) => self.ask(asking, None),
            Some((Question::Elsewhere { .. }, asking)) => {
                let takeover = true;
                self.ask(Asking { takeover, ..asking }, None)
            }
            Some((Question::InUse { claim, .. }, asking)) => self.ask(asking, Some(claim)),
            None => vec![],
        }
    }

    /// No to the question, or the notice was read.
    pub fn dismiss(&mut self) {
        self.question = None;
        self.notice = None;
    }

    pub fn leave(&mut self) -> Vec<Effect> {
        self.asking = None;
        self.question = None;
        let Some((_, call, generation)) = self.line() else {
            return vec![];
        };
        let mut effects = self.close(None);
        effects.push(Effect::Leave { call, generation });
        effects
    }

    pub fn decline(&mut self, call: &Id) -> Vec<Effect> {
        match self.calls.get_mut(call) {
            Some(known) if known.call.status == CallStatus::Ringing => {
                known.quiet = true;
                vec![Effect::Decline(call.clone())]
            }
            _ => vec![],
        }
    }

    pub fn stay(&self) -> Vec<Effect> {
        let alone = self.seat.iter().filter(|seat| seat.alone_at.is_some());
        alone
            .map(|seat| Effect::Stay {
                call: seat.call.clone(),
                generation: seat.generation,
            })
            .collect()
    }

    /// Changes what is sent. It also says how the next call begins. Whoever was
    /// silenced can't unmute.
    pub fn set_media(&mut self, mut media: Media) -> Vec<Effect> {
        media.muted |= self.is_silenced();
        if media == self.media {
            return vec![];
        }
        self.media = media;
        if let Some(seat) = &mut self.seat
            && !media.sharing
        {
            seat.share_seen = false;
        }
        self.say_media()
    }

    fn say_media(&self) -> Vec<Effect> {
        let seat = self.seat.iter();
        seat.map(|seat| Effect::SetMedia {
            call: seat.call.clone(),
            generation: seat.generation,
            media: self.media,
        })
        .collect()
    }

    // What came back.

    /// `None` if the server gave no answer to use. The caller has said so then.
    pub fn entered(&mut self, ask: u32, answer: Option<Entry>, now: u64) -> Vec<Effect> {
        let current = self.asking.take_if(|asking| asking.ask == ask);
        let Some(asking) = current else {
            // The person moved on while the server was seating them.
            return match answer {
                Some(Entry::Joined {
                    call, generation, ..
                }) => vec![Effect::Leave {
                    call: call.id,
                    generation,
                }],
                _ => vec![],
            };
        };
        match answer {
            None => vec![],
            Some(Entry::Joined {
                call, generation, ..
            }) => self.sit(*call, generation, now),
            Some(Entry::Elsewhere { call, channel }) => {
                self.question = Some((Question::Elsewhere { call, channel }, asking));
                vec![]
            }
            // The present call, if there is one, goes on.
            Some(Entry::Full) => self.note(None, Notice::Full),
            Some(Entry::Ended) => self.note(None, Notice::Ended),
            Some(Entry::Off) => self.note(None, Notice::Off),
        }
    }

    fn note(&mut self, call: Option<Id>, notice: Notice) -> Vec<Effect> {
        self.notice = Some((call, notice));
        vec![]
    }

    fn sit(&mut self, call: Call, generation: i64, now: u64) -> Vec<Effect> {
        let mut effects = self.close(None);
        self.notice = None;
        // Neither goes on by itself: both start with a click in the new call.
        self.media.camera = false;
        self.media.sharing = false;
        self.lines += 1;
        self.seat = Some(Seat {
            call: call.id.clone(),
            generation,
            room: call.room,
            line: self.lines,
            old: None,
            link: Link::Connecting,
            good_since: None,
            failures: 0,
            again_at: None,
            allowed: vec![],
            alone_at: None,
            reported_at: None,
            share_seen: false,
            transcript: None,
            held_until: None,
            unseen_since: None,
        });
        effects.push(Effect::Connect(self.lines));
        // The stream may already know something newer.
        self.keep(call, now);
        effects.extend(self.check(now));
        if self.seat.is_some() && self.media != Media::default() {
            effects.extend(self.say_media());
        }
        effects
    }

    /// The same for [`Effect::EnterMeeting`].
    pub fn entered_meeting(
        &mut self,
        ask: u32,
        answer: Option<MeetingEntry>,
        now: u64,
    ) -> Vec<Effect> {
        let answer = match answer {
            Some(MeetingEntry::Entered { entry }) => return self.entered(ask, Some(entry), now),
            None => return self.entered(ask, None, now),
            Some(answer) => answer,
        };
        let Some(asking) = self.asking.take_if(|asking| asking.ask == ask) else {
            return vec![];
        };
        let notice = match answer {
            MeetingEntry::InUse {
                claim,
                count,
                people,
            } => {
                let question = Question::InUse {
                    claim,
                    count,
                    people,
                };
                self.question = Some((question, asking));
                return vec![];
            }
            MeetingEntry::NotOpen { opens_at } => Notice::NotOpen { opens_at },
            MeetingEntry::MustAsk => Notice::MustAsk,
            MeetingEntry::Occupied => Notice::Occupied,
            MeetingEntry::Ended | MeetingEntry::Entered { .. } => Notice::Ended,
        };
        self.note(None, notice)
    }

    /// What `calls.grant` said for a line. Only a grant leads to a connection.
    pub fn granted(&mut self, line: Line, answer: &Granted) -> Vec<Effect> {
        let Some(seat) = self.seat.as_mut().filter(|seat| seat.line == line) else {
            return vec![];
        };
        match answer {
            Granted::Grant { grant } => {
                seat.room = seat.room.max(grant.room);
                vec![]
            }
            Granted::Taken => self.close(Some(Notice::TakenOver)),
            Granted::Gone => self.close(Some(Notice::Gone)),
            Granted::Off => self.close(Some(Notice::Stopped)),
        }
    }

    pub fn connected(&mut self, line: Line, now: u64) -> Vec<Effect> {
        let Some(seat) = self.seat.as_mut().filter(|seat| seat.line == line) else {
            return vec![];
        };
        seat.link = Link::Up;
        seat.good_since = Some(now);
        seat.again_at = None;
        let mut effects: Vec<_> = seat
            .old
            .take()
            .map(Effect::Disconnect)
            .into_iter()
            .collect();
        effects.extend(self.report(now));
        effects
    }

    /// The engine is repairing it.
    pub fn shaken(&mut self, line: Line) {
        if let Some(seat) = self.seat.as_mut().filter(|seat| seat.line == line)
            && seat.link == Link::Up
        {
            seat.link = Link::Lost;
        }
    }

    /// The engine is finished with a line. `lost` if it tried for as long as it
    /// makes sense. Anything else is LiveKit's word against the server's, and
    /// the server's counts: it may have moved the call, or not know yet.
    pub fn over(&mut self, line: Line, lost: bool, now: u64) -> Vec<Effect> {
        let Some(seat) = self.seat.as_mut().filter(|seat| seat.line == line) else {
            return vec![];
        };
        let good = seat.good_since.take();
        if good.is_some_and(|since| now.saturating_sub(since) >= GOOD_MS) {
            seat.failures = 0;
        }
        if seat.link == Link::Up {
            seat.link = Link::Lost;
        }
        let Some(pause) = PAUSES_MS.get(seat.failures).filter(|_| !lost) else {
            let leave = Effect::Leave {
                call: seat.call.clone(),
                generation: seat.generation,
            };
            let mut effects = self.close(Some(Notice::Lost));
            effects.push(leave);
            return effects;
        };
        seat.failures += 1;
        seat.again_at = Some(now + pause);
        vec![]
    }

    /// The whole list, at first and whenever what the account may see changed.
    pub fn listed(&mut self, list: Calls, now: u64) -> Vec<Effect> {
        let turned_off = self.available == Some(true) && !list.available;
        self.available = Some(list.available);
        if !list.available {
            self.stop(&list, turned_off, now);
        }
        let mut effects = vec![];
        if let Some(seat) = &self.seat
            && self.was_stopped(&seat.call)
        {
            effects = self.close(Some(Notice::Stopped));
        }
        self.calls.retain(|id, known| {
            known.call.status == CallStatus::Ended
                || self.seat.as_ref().is_some_and(|seat| seat.call == *id)
                || list.calls.iter().any(|call| call.id == *id)
        });
        if let Some(seat) = &mut self.seat
            && !list.calls.iter().any(|call| call.id == seat.call)
        {
            seat.unseen_since.get_or_insert(now);
        }
        for call in list.calls {
            effects.extend(self.heard(call, now));
        }
        effects
    }

    /// There are no calls any more. Those that the server doesn't list have ended
    /// for that reason, and so have those whose end came just before.
    fn stop(&mut self, list: &Calls, turned_off: bool, now: u64) {
        for (id, known) in &mut self.calls {
            let gone = known.call.status != CallStatus::Ended
                && !list.calls.iter().any(|call| call.id == *id);
            let just_now = |at: u64| now.saturating_sub(at) < UNSEEN_MS;
            if gone || (turned_off && known.ended_at.is_some_and(just_now)) {
                known.call.status = CallStatus::Ended;
                known.ended_at.get_or_insert(now);
                known.stopped = has_no_other_reason(&known.call);
            }
        }
        if let Some((Some(id), notice)) = &mut self.notice
            && matches!(notice, Notice::Ended | Notice::Gone | Notice::Lost)
            && self.calls.get(id).is_some_and(|known| known.stopped)
        {
            *notice = Notice::Stopped;
        }
    }

    pub fn changed(&mut self, change: CallChange, now: u64) -> Vec<Effect> {
        if let Some(call) = change.call {
            return self.heard(call, now);
        }
        match &mut self.seat {
            Some(seat) if seat.call == change.id => {
                seat.unseen_since.get_or_insert(now);
            }
            _ => {
                self.calls.remove(&change.id);
            }
        }
        vec![]
    }

    fn heard(&mut self, call: Call, now: u64) -> Vec<Effect> {
        let id = call.id.clone();
        self.explain(&call);
        if !self.keep(call, now) {
            return vec![];
        }
        if self.seat.as_ref().is_some_and(|seat| seat.call == id) {
            self.check(now)
        } else {
            vec![]
        }
    }

    /// Fills in why the seat was lost, if that wasn't known at that moment.
    fn explain(&mut self, call: &Call) {
        if let Some((Some(id), notice @ Notice::Gone)) = &mut self.notice
            && *id == call.id
            && let Some(reason) = reason(call)
        {
            *notice = reason;
        }
    }

    /// Whether it was news.
    fn keep(&mut self, call: Call, now: u64) -> bool {
        let known = self.calls.get(&call.id);
        if known.is_some_and(|known| known.call.version >= call.version) {
            // The same version again still shows that the call is there.
            if let Some(seat) = self.seat.as_mut().filter(|seat| seat.call == call.id) {
                seat.unseen_since = None;
            }
            return false;
        }
        let quiet = known.is_some_and(|known| known.quiet);
        let over = call.status == CallStatus::Ended;
        // One that was over before we heard of it can have any reason.
        let was_live = known.is_some_and(|known| known.call.status != CallStatus::Ended);
        let ended_at = match known.and_then(|known| known.ended_at) {
            None if over && was_live => Some(now),
            at => at.filter(|_| over),
        };
        let stops = was_live && self.available == Some(false) && has_no_other_reason(&call);
        let stopped = over && (stops || known.is_some_and(|known| known.stopped));
        let left = (call.started_at + RING_MS - call.server_now).max(0);
        let ring_until = now + left.unsigned_abs();
        if let Some(seat) = self.seat.as_mut().filter(|seat| seat.call == call.id) {
            seat.unseen_since = None;
            seat.alone_at = call
                .alone_deadline
                .map(|end| now + (end - call.server_now).max(0).unsigned_abs());
        }
        let known = Known {
            ring_until,
            quiet,
            ended_at,
            stopped,
            call,
        };
        self.calls.insert(known.call.id.clone(), known);
        true
    }

    /// Compares the newest state of the call with the seat that we think we have.
    fn check(&mut self, now: u64) -> Vec<Effect> {
        let Some(seat) = &mut self.seat else {
            return vec![];
        };
        let Some(Known { call, .. }) = self.calls.get(&seat.call) else {
            return vec![];
        };
        let own = call.participants.iter().find(|row| row.user == self.me);
        let own = match own {
            Some(own) if call.status != CallStatus::Ended => own,
            _ => {
                let notice = reason(call).unwrap_or(Notice::Gone);
                return self.close(Some(notice));
            }
        };
        if own.generation > seat.generation {
            return self.close(Some(Notice::TakenOver));
        }
        let mut effects = vec![];
        if call.room > seat.room {
            seat.room = call.room;
            effects.extend(seat.old.replace(seat.line).map(Effect::Disconnect));
            self.lines += 1;
            seat.line = self.lines;
            seat.again_at = None;
            seat.allowed.clear();
            effects.push(Effect::Connect(seat.line));
        }
        let others = call.participants.iter().filter(|row| row.user != self.me);
        let allowed: Vec<String> = others.map(|row| row.identity.clone()).collect();
        if allowed != seat.allowed {
            for line in seat.old.into_iter().chain([seat.line]) {
                effects.push(Effect::Allow {
                    line,
                    identities: allowed.clone(),
                });
            }
            seat.allowed = allowed;
        }
        if call.transcript != seat.transcript {
            seat.transcript.clone_from(&call.transcript);
            // Whoever is heard already goes on. What the transcriber gets waits
            // for the notice by itself.
            let held = seat.held_until.is_some();
            let hold = call.transcript.is_some() && (held || seat.link == Link::Connecting);
            seat.held_until = hold.then(|| now + NOTICE_MS.unsigned_abs());
            if hold != held {
                effects.push(Effect::Hold(hold));
            }
        }
        let mut media = self.media;
        let rights = own.rights.unwrap_or_default();
        media.muted |= own.silenced;
        if media.camera && !rights.camera {
            media.camera = false;
            effects.push(Effect::StopCamera);
        }
        let shares = call.sharer.as_ref();
        if shares == Some(&self.me) {
            seat.share_seen = true;
        }
        let replaced = seat.share_seen && shares != Some(&self.me);
        if media.sharing && (replaced || !rights.share) {
            media.sharing = false;
            seat.share_seen = false;
            effects.push(Effect::StopShare);
        }
        if media != self.media {
            self.media = media;
            effects.extend(self.say_media());
        }
        effects.extend(self.report(now));
        effects
    }

    /// Only an app with a connection that works can say that the call goes on.
    fn report(&mut self, now: u64) -> Option<Effect> {
        let wanted = self.call().is_some_and(|call| call.report);
        let seat = self.seat.as_mut()?;
        if !wanted {
            seat.reported_at = None;
            return None;
        }
        let due = seat.reported_at.is_none_or(|at| now >= at + REPORT_MS);
        if seat.link != Link::Up || !due {
            return None;
        }
        seat.reported_at = Some(now);
        Some(Effect::Report {
            call: seat.call.clone(),
            generation: seat.generation,
        })
    }

    /// Call it about once a second.
    pub fn tick(&mut self, now: u64) -> Vec<Effect> {
        let Some(seat) = &mut self.seat else {
            return vec![];
        };
        if seat.unseen_since.is_some_and(|at| now >= at + UNSEEN_MS) {
            // It was only kept for the seat. Nobody may show who is in it any longer.
            let call = seat.call.clone();
            self.calls.remove(&call);
            return self.close(Some(Notice::Gone));
        }
        let mut effects = vec![];
        if seat.held_until.is_some_and(|at| now >= at) {
            seat.held_until = None;
            effects.push(Effect::Hold(false));
        }
        if seat.again_at.is_some_and(|at| now >= at) {
            seat.again_at = None;
            self.lines += 1;
            seat.line = self.lines;
            effects.push(Effect::Connect(seat.line));
            effects.push(Effect::Allow {
                line: seat.line,
                identities: seat.allowed.clone(),
            });
        }
        effects.extend(self.report(now));
        effects
    }

    fn close(&mut self, notice: Option<Notice>) -> Vec<Effect> {
        let Some(seat) = self.seat.take() else {
            return vec![];
        };
        if let Some(notice) = notice {
            let notice = match notice {
                Notice::Ended | Notice::Gone | Notice::Lost if self.available == Some(false) => {
                    Notice::Stopped
                }
                other => other,
            };
            self.notice = Some((Some(seat.call), notice));
        }
        self.media.camera = false;
        self.media.sharing = false;
        seat.old
            .into_iter()
            .chain([seat.line])
            .map(Effect::Disconnect)
            .collect()
    }
}

/// Whether the end of a call says nothing else about why it ended.
fn has_no_other_reason(call: &Call) -> bool {
    !matches!(
        call.ended_because,
        Some(EndedBecause::Alone | EndedBecause::Unanswered)
    )
}

/// Why somebody whose seat is gone isn't in the call any more.
fn reason(call: &Call) -> Option<Notice> {
    if let Some(out) = &call.put_out {
        let ask = out.ask.clone();
        return Some(match out.because {
            PutOutBecause::Removed => Notice::Removed { ask },
            PutOutBecause::Meeting => Notice::Meeting { ask },
        });
    }
    if call.status != CallStatus::Ended {
        return None;
    }
    Some(match call.ended_because {
        Some(EndedBecause::Alone) => Notice::Alone {
            after_seconds: call.alone_timeout_seconds,
        },
        Some(EndedBecause::Lost) => Notice::Lost,
        _ => Notice::Ended,
    })
}

#[cfg(test)]
mod tests;
