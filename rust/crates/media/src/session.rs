//! The call session as a state machine without a network or a clock.
//!
//! The engine feeds it what the person did, what the server said and what the
//! transport reported, and carries out the [`Effect`]s it returns. Times are
//! milliseconds on the caller's own steady clock.

use std::collections::BTreeMap;

use crate::control::{
    CallId, CallSnapshot, CallStatus, ChannelId, ClientId, EndedBecause, Generation, Grant,
    JoinTarget, Joined, Participant, PutOut, Refusal, SeatIdentity, ServerEvent, TranscriptId,
    UserId,
};

/// How often the server hears that the connection works, while it asks.
pub const REPORT_MS: u64 = 60_000;
/// How long the notice about a transcript is on screen before the person is
/// heard, so that they can keep their voice out of it. The server has the same
/// number in `transcripts::NOTICE_MS`.
pub const NOTICE_MS: u64 = 3_000;
/// How long before a solo call ends the warning shows.
pub const ALONE_WARNING_MS: u64 = 60_000;
/// How long a lost connection is retried. The server frees a seat that LiveKit
/// doesn't have after 75 seconds, so trying much longer can't succeed.
pub const GIVE_UP_MS: u64 = 60_000;
/// How long a call that has ended is remembered, so that older news can't bring it back. The
/// server forgets it after five minutes without a word.
const ENDED_MS: u64 = 5 * 60_000;
/// A grant this close to its end isn't worth connecting with.
const GRANT_MARGIN_MS: u64 = 5_000;
const BACKOFF_MS: [u64; 5] = [0, 1_000, 2_000, 4_000, 8_000];

/// Tells answers for the current call from answers for one that is over.
pub type Epoch = u64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    Claim {
        epoch: Epoch,
        target: JoinTarget,
        takeover: bool,
    },
    FetchGrant {
        epoch: Epoch,
        call: CallId,
        seat: Generation,
    },
    /// Replaces the connection there is, if any. One to another room is gone by then.
    Connect {
        epoch: Epoch,
        grant: Grant,
    },
    Disconnect,
    StartMedia,
    StopMedia,
    Leave {
        call: CallId,
        seat: Generation,
    },
    End {
        call: CallId,
        seat: Generation,
    },
    Decline(CallId),
    /// Tell the server that the connection to LiveKit works.
    Report {
        epoch: Epoch,
        call: CallId,
        seat: Generation,
    },
    Stay {
        call: CallId,
        seat: Generation,
    },
}

/// What the transport reports about one connection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkEvent {
    Connected,
    /// The SDK is repairing the connection by itself.
    Resuming,
    Resumed,
    /// The room refused the token: expired, revoked or malformed.
    Unauthorized,
    /// It ended, or never came up.
    Lost,
    /// The server removed this participant.
    Removed,
    /// Another connection used the same identity.
    Replaced,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Link {
    Connecting,
    Connected,
    /// Interrupted, and the SDK is repairing it.
    Resuming,
    /// Gone, or left because the call has moved to a new room. A new connection with a new grant
    /// is on its way.
    Restarting,
}

/// Why a call ended for this device without the person leaving it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notice {
    Alone {
        timeout_seconds: Option<u32>,
    },
    /// The call itself ended.
    Closed,
    /// Nobody answered.
    Unanswered,
    Removed,
    /// Joined on another device.
    Displaced,
    /// The media server couldn't be reached for too long.
    Lost,
    /// The workspace has no calls any more.
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranscriptNotice {
    /// The app hasn't said that it is on screen.
    Missing,
    /// On screen, but not for long enough yet.
    Showing,
    /// It was on screen for [`NOTICE_MS`].
    Stood,
}

/// The call is being transcribed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Transcription {
    pub transcript: TranscriptId,
    pub notice: TranscriptNotice,
    /// None of our sound leaves until the notice has stood, because we came into
    /// a call that was already transcribed. If the transcript starts in the
    /// middle of a call, the call goes on: the server's rule is about the sound
    /// for the transcriber, and that waits for [`TranscriptNotice::Stood`].
    pub holds_sound: bool,
    /// When the app showed the notice.
    since: Option<u64>,
}

/// "You're in a call on another device. Switch to this one?"
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Elsewhere {
    pub call: CallId,
    pub channel: Option<ChannelId>,
    target: JoinTarget,
}

struct Active {
    epoch: Epoch,
    call: CallSnapshot,
    seat: Generation,
    room_generation: u64,
    link: Link,
    was_connected: bool,
    lost_at: Option<u64>,
    attempts: usize,
    retry_at: Option<u64>,
    refused_token: bool,
    /// When the next report is due, while the server asks for them.
    report_at: Option<u64>,
    alone_at: Option<u64>,
    transcription: Option<Transcription>,
}

struct Claim {
    epoch: Epoch,
    target: JoinTarget,
}

pub struct Session {
    user: UserId,
    client: ClientId,
    epoch: Epoch,
    active: Option<Active>,
    claim: Option<Claim>,
    prompt: Option<Elsewhere>,
    notice: Option<Notice>,
    refusal: Option<Refusal>,
    /// The call that the notice or the refusal is about.
    about: Option<CallId>,
    calls: BTreeMap<CallId, CallSnapshot>,
    /// Those that have ended, and when we first looked at each.
    ended: BTreeMap<CallId, u64>,
}

impl Session {
    pub fn new(user: UserId, client: ClientId) -> Self {
        Self {
            user,
            client,
            epoch: 0,
            active: None,
            claim: None,
            prompt: None,
            notice: None,
            refusal: None,
            about: None,
            calls: BTreeMap::new(),
            ended: BTreeMap::new(),
        }
    }

    // What the person sees.

    pub fn call(&self) -> Option<&CallSnapshot> {
        self.active.as_ref().map(|active| &active.call)
    }

    pub fn seat(&self) -> Option<(CallId, Generation)> {
        self.active
            .as_ref()
            .map(|active| (active.call.id.clone(), active.seat))
    }

    /// Our own row in the call that we are in, if it is about our seat.
    pub fn own(&self) -> Option<&Participant> {
        let active = self.active.as_ref()?;
        let mine = |row: &&Participant| row.user == self.user && row.generation == active.seat;
        active.call.participants.iter().find(mine)
    }

    pub fn link(&self) -> Option<Link> {
        self.active.as_ref().map(|active| active.link)
    }

    pub fn joining(&self) -> bool {
        self.claim.is_some()
    }

    pub fn elsewhere(&self) -> Option<&Elsewhere> {
        self.prompt.as_ref()
    }

    pub fn notice(&self) -> Option<Notice> {
        self.notice
    }

    pub fn refusal(&self) -> Option<&Refusal> {
        self.refusal.as_ref()
    }

    /// Why we were put out or can't come in, and who to ask. The transport can
    /// remove us before the server's snapshot says this, so it may come later.
    pub fn put_out(&self) -> Option<&PutOut> {
        if self.notice != Some(Notice::Removed) && self.refusal != Some(Refusal::Forbidden) {
            return None;
        }
        self.calls.get(self.about.as_ref()?)?.put_out.as_ref()
    }

    pub fn transcription(&self) -> Option<&Transcription> {
        self.active.as_ref()?.transcription.as_ref()
    }

    /// None of our sound may leave yet. See [`Transcription::holds_sound`].
    pub fn holds_sound(&self) -> bool {
        self.transcription().is_some_and(|about| about.holds_sound)
    }

    /// Calls that ring this member now.
    pub fn incoming(&self) -> impl Iterator<Item = &CallSnapshot> {
        self.calls
            .values()
            .filter(|call| call.status == CallStatus::Ringing && call.ringing.contains(&self.user))
    }

    /// The live call that another of this member's devices is in.
    pub fn on_another_device(&self) -> Option<&CallSnapshot> {
        self.calls.values().find(|call| {
            call.status != CallStatus::Ended
                && call.participants.iter().any(|row| {
                    row.user == self.user
                        && row
                            .client
                            .as_ref()
                            .is_some_and(|client| *client != self.client)
                })
        })
    }

    /// Time left before a solo call ends, once it is short enough to warn about.
    pub fn alone_remaining(&self, now: u64) -> Option<u64> {
        let left = self.active.as_ref()?.alone_at?.checked_sub(now)?;
        (left > 0 && left <= ALONE_WARNING_MS).then_some(left)
    }

    /// Everyone in the call but us.
    pub fn others(&self) -> impl Iterator<Item = &Participant> {
        self.call()
            .into_iter()
            .flat_map(|call| &call.participants)
            .filter(|row| row.user != self.user)
    }

    /// The seats whose media may be played.
    pub fn admitted(&self) -> Vec<SeatIdentity> {
        self.others().map(|row| row.identity.clone()).collect()
    }

    // What the person does.

    pub fn join(&mut self, target: JoinTarget) -> Vec<Effect> {
        // Taking a seat that we hold would open a new generation and drop a
        // connection that works.
        if self
            .claim
            .as_ref()
            .is_some_and(|claim| claim.target == target)
            || self.call().is_some_and(|call| reaches(&target, call))
        {
            return vec![];
        }
        self.notice = None;
        self.refusal = None;
        if let Some(call) = self.on_another_device() {
            self.prompt = Some(Elsewhere {
                call: call.id.clone(),
                channel: call.channel.clone(),
                target,
            });
            return vec![];
        }
        self.claim(target, false)
    }

    /// "Switch to this device."
    pub fn take_over(&mut self) -> Vec<Effect> {
        match self.prompt.take() {
            Some(prompt) => self.claim(prompt.target, true),
            None => vec![],
        }
    }

    pub fn dismiss(&mut self) {
        self.prompt = None;
        self.notice = None;
        self.refusal = None;
    }

    pub fn leave(&mut self) -> Vec<Effect> {
        // An answer to an open claim is now for nobody. See `claimed`.
        self.claim = None;
        self.prompt = None;
        let Some((call, seat)) = self.seat() else {
            return vec![];
        };
        let mut effects = self.close(None);
        effects.push(Effect::Leave { call, seat });
        effects
    }

    /// Ends the call for everyone.
    pub fn end(&mut self) -> Vec<Effect> {
        let Some((call, seat)) = self.seat() else {
            return vec![];
        };
        let mut effects = self.close(None);
        effects.push(Effect::End { call, seat });
        effects
    }

    pub fn decline(&mut self, call: &CallId) -> Vec<Effect> {
        if self.incoming().any(|ringing| ringing.id == *call) {
            vec![Effect::Decline(call.clone())]
        } else {
            vec![]
        }
    }

    pub fn stay(&self) -> Vec<Effect> {
        self.active
            .iter()
            .filter(|active| active.alone_at.is_some())
            .map(|active| Effect::Stay {
                call: active.call.id.clone(),
                seat: active.seat,
            })
            .collect()
    }

    /// The notice about this transcript is on screen, or was taken away. Taken
    /// away too early, it has to stand for the whole time again.
    pub fn notice_shown(&mut self, transcript: &TranscriptId, shown: bool, now: u64) {
        let about = self.active.as_mut().and_then(|a| a.transcription.as_mut());
        if let Some(about) = about
            && about.transcript == *transcript
            && about.notice != TranscriptNotice::Stood
        {
            about.since = shown.then_some(about.since.unwrap_or(now));
            about.notice = match shown {
                true => TranscriptNotice::Showing,
                false => TranscriptNotice::Missing,
            };
        }
    }

    // What came back.

    pub fn claimed(
        &mut self,
        epoch: Epoch,
        answer: Result<Joined, Refusal>,
        now: u64,
    ) -> Vec<Effect> {
        let Some(claim) = self.claim.take_if(|claim| claim.epoch == epoch) else {
            // The person moved on while the server was seating us: give it back.
            // Naming the seat makes this harmless if a newer claim replaced it.
            return match answer {
                Ok(joined) => vec![Effect::Leave {
                    call: joined.call.id,
                    seat: joined.generation,
                }],
                Err(_) => vec![],
            };
        };
        let joined = match answer {
            Ok(joined) => joined,
            Err(Refusal::Elsewhere { call, channel }) => {
                self.prompt = Some(Elsewhere {
                    call,
                    channel,
                    target: claim.target,
                });
                return vec![];
            }
            Err(refusal) => {
                // The call we were in, if any, goes on.
                self.refusal = Some(refusal);
                self.about = self
                    .calls
                    .values()
                    .find(|call| call.status != CallStatus::Ended && reaches(&claim.target, call))
                    .map(|call| call.id.clone());
                return vec![];
            }
        };
        let mut effects = self.close(None);
        self.notice = None;
        // A snapshot from the stream can overtake the answer.
        let call = match self.calls.get(&joined.call.id) {
            Some(known) if known.version > joined.call.version => known.clone(),
            _ => joined.call,
        };
        self.calls.insert(call.id.clone(), call.clone());
        let mut active = Active {
            epoch,
            alone_at: alone_at(&call, now),
            seat: joined.generation,
            room_generation: call.room_generation,
            call,
            link: Link::Connecting,
            was_connected: false,
            lost_at: None,
            attempts: 0,
            retry_at: None,
            refused_token: false,
            report_at: None,
            transcription: None,
        };
        active.follow_transcript();
        effects.extend([Effect::StartMedia, active.fetch()]);
        self.active = Some(active);
        effects.extend(self.check_seat(now));
        effects
    }

    pub fn granted(
        &mut self,
        epoch: Epoch,
        answer: Result<Grant, Refusal>,
        server_now: Option<u64>,
        now: u64,
    ) -> Vec<Effect> {
        let Some(active) = self.current(epoch) else {
            return vec![];
        };
        let is_up = matches!(active.link, Link::Connected | Link::Resuming);
        match answer {
            // The call has moved, and the roster hasn't said so yet. It makes no difference who
            // says it first.
            Ok(grant)
                if is_up
                    && grant.generation == active.seat
                    && grant.room_generation > active.room_generation =>
            {
                active.move_to(grant.room_generation, now)
            }
            // From before the connection that there is now. It would only replace that one.
            Ok(_) | Err(Refusal::Unreachable) if is_up => vec![],
            Ok(grant) if grant.generation != active.seat => self.close(Some(Notice::Displaced)),
            Ok(grant) if server_now.is_some_and(|at| at + GRANT_MARGIN_MS >= grant.expires_at) => {
                self.lost(now)
            }
            // For a room that the call has left, to shut someone out. They can still be there.
            Ok(grant) if grant.room_generation < active.room_generation => self.lost(now),
            Ok(grant) => {
                active.room_generation = grant.room_generation;
                vec![Effect::Connect { epoch, grant }]
            }
            Err(refusal) => self.refused(refusal, now),
        }
    }

    /// What the server said to a report.
    pub fn reported(&mut self, epoch: Epoch, answer: Result<(), Refusal>, now: u64) -> Vec<Effect> {
        match answer {
            Err(refusal) if refusal != Refusal::Unreachable && self.current(epoch).is_some() => {
                self.refused(refusal, now)
            }
            _ => vec![],
        }
    }

    pub fn link_event(&mut self, epoch: Epoch, event: LinkEvent, now: u64) -> Vec<Effect> {
        let Some(active) = self.current(epoch) else {
            return vec![];
        };
        match event {
            LinkEvent::Connected | LinkEvent::Resumed => {
                active.link = Link::Connected;
                active.was_connected = true;
                active.lost_at = None;
                active.attempts = 0;
                active.retry_at = None;
                active.refused_token = false;
                vec![]
            }
            LinkEvent::Resuming => {
                active.link = Link::Resuming;
                vec![]
            }
            LinkEvent::Lost => self.lost(now),
            LinkEvent::Unauthorized if !active.refused_token => {
                active.refused_token = true;
                self.lost(now)
            }
            // A second fresh token refused too: the server has shut us out.
            LinkEvent::Unauthorized | LinkEvent::Removed => self.close(Some(Notice::Removed)),
            LinkEvent::Replaced => self.close(Some(Notice::Displaced)),
        }
    }

    pub fn server(&mut self, event: ServerEvent, now: u64) -> Vec<Effect> {
        let call = match event {
            ServerEvent::Reset => {
                self.calls.clear();
                return vec![];
            }
            ServerEvent::Gone(id) => {
                self.calls.remove(&id);
                if self.prompt.as_ref().is_some_and(|prompt| prompt.call == id) {
                    self.prompt = None;
                }
                return match self.call().is_some_and(|call| call.id == id) {
                    true => self.close(Some(Notice::Removed)),
                    false => vec![],
                };
            }
            ServerEvent::Call(call) => call,
        };
        if self
            .calls
            .get(&call.id)
            .is_some_and(|known| known.version >= call.version)
        {
            return vec![];
        }
        if call.status == CallStatus::Ended {
            // Kept, so that an older snapshot can't bring the call back.
            if self
                .prompt
                .as_ref()
                .is_some_and(|prompt| prompt.call == call.id)
            {
                self.prompt = None;
            }
        }
        self.calls.insert(call.id.clone(), call.clone());
        match &mut self.active {
            Some(active) if active.call.id == call.id && active.call.version < call.version => {
                active.alone_at = alone_at(&call, now);
                active.call = call;
                active.follow_transcript();
                self.check_seat(now)
            }
            _ => vec![],
        }
    }

    /// Drops the calls that ended long ago, but for the one that somebody still reads about.
    fn forget(&mut self, now: u64) {
        let Self {
            calls,
            ended,
            about,
            ..
        } = self;
        calls.retain(|id, call| {
            if call.status != CallStatus::Ended {
                return true;
            }
            let since = *ended.entry(id.clone()).or_insert(now);
            now.saturating_sub(since) < ENDED_MS || about.as_ref() == Some(id)
        });
        ended.retain(|id, _| calls.contains_key(id));
    }

    pub fn tick(&mut self, now: u64) -> Vec<Effect> {
        self.forget(now);
        let Some(active) = &mut self.active else {
            return vec![];
        };
        if let Some(about) = &mut active.transcription
            // Both times are cut to whole milliseconds, so one more is certain.
            && about.since.is_some_and(|since| now > since + NOTICE_MS)
        {
            about.notice = TranscriptNotice::Stood;
            about.holds_sound = false;
            about.since = None;
        }
        let mut effects = vec![];
        if !active.call.report {
            active.report_at = None;
        } else if active.link == Link::Connected && active.report_at.is_none_or(|at| now >= at) {
            active.report_at = Some(now + REPORT_MS);
            effects.push(Effect::Report {
                epoch: active.epoch,
                call: active.call.id.clone(),
                seat: active.seat,
            });
        }
        if active.retry_at.is_some_and(|at| now >= at) {
            active.retry_at = None;
            effects.push(active.fetch());
        }
        effects
    }

    // Inside.

    fn current(&mut self, epoch: Epoch) -> Option<&mut Active> {
        self.active.as_mut().filter(|active| active.epoch == epoch)
    }

    fn claim(&mut self, target: JoinTarget, takeover: bool) -> Vec<Effect> {
        self.epoch += 1;
        self.claim = Some(Claim {
            epoch: self.epoch,
            target: target.clone(),
        });
        vec![Effect::Claim {
            epoch: self.epoch,
            target,
            takeover,
        }]
    }

    fn close(&mut self, notice: Option<Notice>) -> Vec<Effect> {
        if notice.is_some() {
            self.notice = notice;
            self.about = self.call().map(|call| call.id.clone());
        }
        match self.active.take() {
            Some(_) => vec![Effect::Disconnect, Effect::StopMedia],
            None => vec![],
        }
    }

    /// The connection is gone. Asks the server for a new grant instead of using
    /// the token again, so that someone who lost access stays out.
    fn lost(&mut self, now: u64) -> Vec<Effect> {
        let Some(active) = &mut self.active else {
            return vec![];
        };
        active.link = active.without();
        let since = *active.lost_at.get_or_insert(now);
        if now.saturating_sub(since) >= GIVE_UP_MS {
            let leave = Effect::Leave {
                call: active.call.id.clone(),
                seat: active.seat,
            };
            let mut effects = self.close(Some(Notice::Lost));
            effects.push(leave);
            return effects;
        }
        let wait = BACKOFF_MS[active.attempts.min(BACKOFF_MS.len() - 1)];
        active.attempts += 1;
        if wait == 0 {
            return vec![active.fetch()];
        }
        active.retry_at = Some(now + wait);
        vec![]
    }

    fn refused(&mut self, refusal: Refusal, now: u64) -> Vec<Effect> {
        match refusal {
            Refusal::Unreachable => self.lost(now),
            Refusal::SeatTaken | Refusal::Elsewhere { .. } => self.close(Some(Notice::Displaced)),
            // A grant is never refused with the last four.
            Refusal::Forbidden
            | Refusal::Full
            | Refusal::NotOpen { .. }
            | Refusal::MustAsk
            | Refusal::InUse { .. }
            | Refusal::Occupied => self.close(Some(Notice::Removed)),
            Refusal::Ended => self.close(Some(Notice::Closed)),
            Refusal::Unavailable => self.close(Some(Notice::Unavailable)),
        }
    }

    /// Compares the newest roster with the seat we think we hold.
    fn check_seat(&mut self, now: u64) -> Vec<Effect> {
        let Some(active) = &mut self.active else {
            return vec![];
        };
        let call = &active.call;
        if call.status == CallStatus::Ended {
            let notice = match call.ended_because {
                Some(EndedBecause::Alone) => Notice::Alone {
                    timeout_seconds: call.alone_timeout_seconds,
                },
                Some(EndedBecause::Unanswered) => Notice::Unanswered,
                Some(EndedBecause::Lost) => Notice::Lost,
                Some(EndedBecause::Finished) | None => Notice::Closed,
            };
            return self.close(Some(notice));
        }
        match call.participants.iter().find(|row| row.user == self.user) {
            None => return self.close(Some(Notice::Removed)),
            Some(row) if row.generation > active.seat => {
                return self.close(Some(Notice::Displaced));
            }
            Some(_) => {}
        }
        if call.room_generation > active.room_generation {
            let room = call.room_generation;
            return active.move_to(room, now);
        }
        vec![]
    }
}

impl Active {
    /// The call moved to a new room to shut someone out, who can still hear and see whatever goes
    /// into the old one. So that ends first, and not once the new one is up.
    fn move_to(&mut self, room: u64, now: u64) -> Vec<Effect> {
        self.room_generation = room;
        self.retry_at = None;
        self.lost_at.get_or_insert(now);
        self.link = self.without();
        vec![Effect::Disconnect, self.fetch()]
    }

    /// What the link is while there is no connection.
    fn without(&self) -> Link {
        if self.was_connected {
            Link::Restarting
        } else {
            Link::Connecting
        }
    }

    /// Each transcript needs a notice of its own, and so does each time that we
    /// come into the call.
    fn follow_transcript(&mut self) {
        let old = self.transcription.take();
        let unheard = !self.was_connected;
        self.transcription = self.call.transcript.clone().map(|transcript| match old {
            Some(old) if old.transcript == transcript => old,
            old => Transcription {
                transcript,
                notice: TranscriptNotice::Missing,
                holds_sound: unheard || old.is_some_and(|old| old.holds_sound),
                since: None,
            },
        });
    }

    fn fetch(&self) -> Effect {
        Effect::FetchGrant {
            epoch: self.epoch,
            call: self.call.id.clone(),
            seat: self.seat,
        }
    }
}

fn reaches(target: &JoinTarget, call: &CallSnapshot) -> bool {
    match target {
        JoinTarget::Call(id) => *id == call.id,
        JoinTarget::Channel { channel, .. } => call.channel.as_ref() == Some(channel),
        JoinTarget::Meeting { call: known, .. } => known.as_ref() == Some(&call.id),
    }
}

/// The solo deadline on our clock.
fn alone_at(call: &CallSnapshot, now: u64) -> Option<u64> {
    call.alone_deadline
        .map(|deadline| now + deadline.saturating_sub(call.server_now))
}

#[cfg(test)]
mod tests;
