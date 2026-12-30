//! Being in a call, without a network, a clock or a renderer. See the README.
//!
//! Times are milliseconds on the caller's own steady clock.
use aulora_api::{
    Id,
    calls::{
        Call, CallChange, CallKind, CallStatus, Calls, EndedBecause, Entry, Granted, Media,
        PutOutBecause, RING_MS, Rights, ShareState,
    },
    meetings::{Claim, MeetingEntry},
};
use std::collections::BTreeMap;

mod answer;
pub mod devices;
pub mod focus;
pub mod guest;
pub mod invite;
pub mod moderate;
pub mod network;
pub mod newest;
pub mod scribe;
mod service;
pub mod stage;
pub mod transcript;
pub use answer::{asked, entry, granted, meeting_entry};
use scribe::Standing;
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
/// How long a call that is over is kept, as on the server.
const ENDED_MS: u64 = 5 * 60 * 1_000;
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
    /// Begins or ends one share, until there is an answer. That goes to
    /// [`Session::share_told`], also if it was the end. There is never a second one on its way.
    Share {
        call: Id,
        generation: i64,
        share: Id,
        on: bool,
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
    /// When it is over and can be forgotten.
    forget_at: Option<u64>,
    /// When it ends because somebody is alone in it.
    alone_at: Option<u64>,
    /// It ended because the server has no calls any more.
    stopped: bool,
}

struct Seat {
    call: Id,
    generation: i64,
    room: i64,
    line: Line,
    link: Link,
    /// When the present line began to work.
    good_since: Option<u64>,
    failures: usize,
    again_at: Option<u64>,
    allowed: Vec<String>,
    reported_at: Option<u64>,
    /// The share that runs, by the name that the server knows it by.
    share: Option<Id>,
    /// The last one whose start has left. The server can run it until it has said that it doesn't.
    begun: Option<Id>,
    /// What is on its way about a share, and whether it begins one.
    saying: Option<(Id, bool)>,
    /// When to say once more that it is over, and how often that had no answer.
    end_again_at: Option<u64>,
    unheard: usize,
    transcript: Option<Id>,
    /// No sound leaves before the notice of the transcript has stood.
    held: bool,
    notice: Standing,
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
    /// How many shares there were, to name the next one.
    shares: u32,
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
            shares: 0,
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
        let held = self.seat.as_ref().is_some_and(|seat| seat.held);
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
        let left = self.alone_at()?.saturating_sub(now);
        (left <= ALONE_WARNING_MS).then_some(left)
    }

    fn alone_at(&self) -> Option<u64> {
        self.calls.get(&self.seat.as_ref()?.call)?.alone_at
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
        let is_alone = self.alone_at().is_some();
        let alone = self.seat.iter().filter(|_| is_alone);
        alone
            .map(|seat| Effect::Stay {
                call: seat.call.clone(),
                generation: seat.generation,
            })
            .collect()
    }

    /// Changes what is sent, all but a share: that is [`Session::share`]. It also says how the
    /// next call begins. Whoever may not speak can't unmute.
    pub fn set_media(&mut self, mut media: Media) -> Vec<Effect> {
        media.muted |= self.own_row().is_some_and(cannot_speak);
        media.sharing = self.media.sharing;
        if media == self.media {
            return vec![];
        }
        self.media = media;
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

    /// This person shares their screen now, or not any more. Each share has a name of its own.
    pub fn share(&mut self, on: bool) -> Vec<Effect> {
        let Some(seat) = &mut self.seat else {
            return vec![];
        };
        if on == seat.share.is_some() {
            return vec![];
        }
        self.media.sharing = on;
        seat.share = None;
        if on {
            self.shares += 1;
            seat.share = Id::new(format!("share-{}", self.shares));
        }
        self.say_share().into_iter().collect()
    }

    /// What the server has to hear about shares next. Nothing before the answer to the last one:
    /// it can put a start off and take the end first, and then the start would come after it.
    fn say_share(&mut self) -> Option<Effect> {
        let seat = self.seat.as_mut().filter(|seat| seat.saying.is_none())?;
        let (share, on) = match (&seat.share, &seat.begun) {
            // It takes the place of any other of ours.
            (Some(own), begun) if begun.as_ref() != Some(own) => (own.clone(), true),
            (None, Some(begun)) if seat.end_again_at.is_none() => (begun.clone(), false),
            _ => return None,
        };
        if on {
            seat.begun = Some(share.clone());
            (seat.end_again_at, seat.unheard) = (None, 0);
        }
        seat.saying = Some((share.clone(), on));
        Some(Effect::Share {
            call: seat.call.clone(),
            generation: seat.generation,
            share,
            on,
        })
    }

    /// What the server said to an [`Effect::Share`], or `None` if it refused or never answered.
    /// An answer about another share says nothing about the present one.
    pub fn share_told(
        &mut self,
        share: &Id,
        on: bool,
        state: Option<ShareState>,
        now: u64,
    ) -> Vec<Effect> {
        let is_it = |(own, begins): &mut (Id, bool)| *own == *share && *begins == on;
        let Some(seat) = &mut self.seat else {
            return vec![];
        };
        if seat.saying.take_if(is_it).is_none() {
            return vec![];
        }
        let is_lost = on && state != Some(ShareState::Shares) && seat.share.as_ref() == Some(share);
        match state {
            Some(ShareState::Shares) if on => {}
            Some(_) => seat.begun = None,
            // It can run there all the same, and everybody would see it.
            None if on => {}
            None => {
                let pause = PAUSES_MS.get(seat.unheard);
                seat.unheard += 1;
                seat.end_again_at = pause.map(|pause| now + pause);
                if pause.is_none() {
                    seat.begun = None;
                }
            }
        }
        let mut effects = vec![];
        if is_lost {
            effects = self.lose_share();
        }
        effects.extend(self.say_share());
        effects
    }

    /// The server never answered that a share is over, and won't be told again. Until then there is
    /// nothing to say to the person: here it ended at once.
    #[must_use]
    pub fn is_end_unheard(&self) -> bool {
        let seat = self.seat.as_ref();
        seat.is_some_and(|seat| seat.unheard > PAUSES_MS.len())
    }

    /// Ends it here. Whether the server still has to hear that, [`Self::say_share`] knows.
    fn lose_share(&mut self) -> Vec<Effect> {
        if let Some(seat) = &mut self.seat {
            seat.share = None;
        }
        self.media.sharing = false;
        vec![Effect::StopShare]
    }

    /// Whether the notice of the transcript is in front of the person now: drawn, and on a
    /// screen that shows it. It has to stand without a break, so say this about once a second,
    /// and at once when it goes away.
    pub fn sees(&mut self, seen: bool, now: u64) -> Vec<Effect> {
        let seat = self.seat.as_mut().filter(|seat| seat.held);
        let Some(seat) = seat.and_then(|seat| seat.notice.has_stood(seen, now).then_some(seat))
        else {
            return vec![];
        };
        seat.held = false;
        vec![Effect::Hold(false)]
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
            link: Link::Connecting,
            good_since: None,
            failures: 0,
            again_at: None,
            allowed: vec![],
            reported_at: None,
            share: None,
            begun: None,
            saying: None,
            end_again_at: None,
            unheard: 0,
            transcript: None,
            held: false,
            notice: Standing::default(),
            unseen_since: None,
        });
        effects.push(Effect::Connect(self.lines));
        // The stream may already know something newer.
        self.keep(call, now);
        effects.extend(self.check(now));
        let is_said = effects
            .iter()
            .any(|effect| matches!(effect, Effect::SetMedia { .. }));
        if self.seat.is_some() && !is_said && self.media != Media::default() {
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

    /// Whether a grant for this line leads into a room that the call has left. Don't connect
    /// with it, and ask again: whoever was put out can still be there.
    #[must_use]
    pub fn is_behind(&self, line: Line, answer: &Granted) -> bool {
        let seat = self.seat.as_ref().filter(|seat| seat.line == line);
        matches!((seat, answer), (Some(seat), Granted::Grant { grant }) if grant.room < seat.room)
    }

    /// What `calls.grant` said for a line. Say it before anything else is asked for, and connect
    /// only if this line is still the present one after it: a grant for a new room ends the line,
    /// and the next one gets its own.
    pub fn granted(&mut self, line: Line, answer: &Granted) -> Vec<Effect> {
        let Some(seat) = self.seat.as_mut().filter(|seat| seat.line == line) else {
            return vec![];
        };
        match answer {
            // The list says the same a moment later, and is no news then.
            Granted::Grant { grant } if grant.room > seat.room => {
                seat.move_to(grant.room, &mut self.lines)
            }
            Granted::Grant { .. } => vec![],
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
        self.report(now).into_iter().collect()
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
                known.forget_at.get_or_insert(now + ENDED_MS);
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
        // Again and again about one that is over doesn't keep it.
        let forget_at = known.and_then(|known| known.forget_at);
        let forget_at = over.then(|| forget_at.unwrap_or(now + ENDED_MS));
        let on_our_clock = |at: i64| now + (at - call.server_now).max(0).unsigned_abs();
        let ring_until = on_our_clock(call.started_at + RING_MS);
        let alone_at = call.alone_deadline.map(on_our_clock);
        if let Some(seat) = self.seat.as_mut().filter(|seat| seat.call == call.id) {
            seat.unseen_since = None;
        }
        let known = Known {
            ring_until,
            quiet,
            ended_at,
            forget_at,
            alone_at,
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
            effects = seat.move_to(call.room, &mut self.lines);
        }
        let others = call.participants.iter().filter(|row| row.user != self.me);
        let allowed: Vec<String> = others.map(|row| row.identity.clone()).collect();
        if allowed != seat.allowed {
            effects.push(Effect::Allow {
                line: seat.line,
                identities: allowed.clone(),
            });
            seat.allowed = allowed;
        }
        if call.transcript != seat.transcript {
            seat.transcript.clone_from(&call.transcript);
            // Whoever is heard already goes on. What the transcriber gets waits
            // for the notice by itself.
            let waits = seat.held || seat.link == Link::Connecting;
            let hold = call.transcript.is_some() && waits;
            seat.notice = Standing::default();
            if hold != seat.held {
                seat.held = hold;
                effects.push(Effect::Hold(hold));
            }
        }
        let mut media = self.media;
        let rights = own.rights.unwrap_or_default();
        // It stays so when they may speak again: only they themselves unmute.
        media.muted |= cannot_speak(own);
        if media.camera && !rights.camera {
            media.camera = false;
            effects.push(Effect::StopCamera);
        }
        // The server knows ours, and somebody else has the screen or nobody. No state has to have
        // shown ours for that: the stream leaves out some in between.
        let is_known = seat.share.is_some() && own.share == seat.share;
        let is_ours = call.sharer.as_ref() == Some(&self.me);
        let is_replaced = is_known && !is_ours;
        if own.share.is_some() && own.share == seat.begun {
            // Its start is done, so that can't come any later, even without an answer.
            if seat.saying.as_ref().is_some_and(|(_, on)| *on) {
                seat.saying = None;
            }
            if !is_ours {
                (seat.begun, seat.end_again_at) = (None, None);
            }
        }
        let is_over = is_replaced || (seat.share.is_some() && !rights.share);
        if media != self.media {
            self.media = media;
            effects.extend(self.say_media());
        }
        if is_over {
            effects.extend(self.lose_share());
        }
        effects.extend(self.say_share());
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
        let told = self.notice.as_ref().and_then(|(call, _)| call.as_ref());
        self.calls
            .retain(|id, known| known.forget_at.is_none_or(|at| now < at) || told == Some(id));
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
        if seat.end_again_at.take_if(|at| now >= *at).is_some() {
            effects.extend(self.say_share());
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
        vec![Effect::Disconnect(seat.line)]
    }
}

impl Seat {
    /// The one way into another room of the call, whoever says first that there is one. The old
    /// line goes first, and at once. The call may move only to leave somebody behind whom LiveKit
    /// doesn't put out, and nothing more may reach them.
    fn move_to(&mut self, room: i64, lines: &mut Line) -> Vec<Effect> {
        let old = self.line;
        *lines += 1;
        (self.room, self.line) = (room, *lines);
        if self.link == Link::Up {
            self.link = Link::Lost;
        }
        self.good_since = None;
        self.again_at = None;
        vec![
            Effect::Disconnect(old),
            Effect::Connect(self.line),
            Effect::Allow {
                line: self.line,
                identities: self.allowed.clone(),
            },
        ]
    }
}

/// Whether the server lets nobody hear them, for whatever reason.
fn cannot_speak(own: &aulora_api::calls::Participant) -> bool {
    own.silenced || own.rights.is_some_and(|rights| !rights.speak)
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
