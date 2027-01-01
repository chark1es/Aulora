//! The person's own voice on its way into a transcript. The server never gets the
//! sound: each client sends its own microphone to the transcriber.
//!
//! The rules are those of "The voice for the transcript" in the README of
//! `aulora-media`, which has them for the desktop. This has no network and no sound.
//! Whoever runs it does what [`Act`] says, and tells what came of it.
use aulora_api::{Code, Id, transcripts::NOTICE_MS};
use serde_json::{Value, json};
use std::collections::VecDeque;

/// 100 ms at 16 kHz in mono, two bytes a sample, the lower one first.
pub const FRAME_BYTES: usize = 3_200;
/// How many frames wait for a connection. That is two seconds.
pub const WAITING: usize = 20;
/// How long a ticket and a connection may take together.
const ATTEMPT_MS: u64 = 10_000;
/// A connection that lasted this long forgives the failures before it.
const HEALTHY_MS: u64 = 10_000;
const MAX_FAILURES: u32 = 8;
const MAX_CONFLICTS: u32 = 4;

/// What to show. Nobody is written down unless this is [`Scribing::Ready`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scribing {
    /// There is no transcript.
    #[default]
    Off,
    /// People can still keep out of it before anything is sent.
    Notice,
    /// The person keeps their voice out.
    KeptOut,
    Connecting,
    /// What they say is sent while the call hears them.
    Ready,
    Reconnecting,
    /// Nothing is sent until they ask for it again.
    Stopped(Stopped),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stopped {
    /// Another of their devices sends it. Unmuting takes it back.
    Elsewhere,
    /// The transcriber has no speech model.
    NoModel,
    /// The transcriber doesn't understand what we send.
    Rejected,
    Unreachable,
    /// The microphone can't be read here.
    Unsupported,
}

impl Scribing {
    /// In the bar of the call, for as long as the transcript runs.
    #[must_use]
    pub fn tag(self) -> &'static str {
        match self {
            Self::KeptOut => "Being transcribed, without your voice",
            Self::Reconnecting => "Being transcribed. Your voice will be again in a moment",
            _ => "Being transcribed",
        }
    }

    /// What everybody has to read, below the bar.
    #[must_use]
    pub fn sentence(self) -> Option<&'static str> {
        match self {
            Self::Notice => Some(
                "This call is being transcribed. What you say is written down, unless you keep your voice out.",
            ),
            Self::Stopped(why) => Some(why.sentence()),
            _ => None,
        }
    }
}

impl Stopped {
    #[must_use]
    pub fn sentence(self) -> &'static str {
        match self {
            Self::Elsewhere => {
                "Your voice goes into the transcript from another device. Mute and unmute yourself here to take it back."
            }
            Self::NoModel => {
                "Your voice isn't in the transcript, because the server has no speech model right now."
            }
            Self::Rejected => {
                "Your voice isn't in the transcript, because this version of Aulora and the server's transcriber don't fit together."
            }
            Self::Unreachable => {
                "Your voice isn't in the transcript, because the transcriber can't be reached."
            }
            Self::Unsupported => {
                "Your voice isn't in the transcript, because this browser can't read the microphone for it."
            }
        }
    }

    /// Whether trying once more can help.
    #[must_use]
    pub fn can_try_again(self) -> bool {
        matches!(self, Self::NoModel | Self::Unreachable)
    }
}

/// Why there is no ticket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The server knows that they keep out, perhaps from another device.
    KeptOut,
    /// The transcript is over, or they aren't in the call.
    Over,
    /// No answer to use. Try again.
    Failed,
}

impl Refusal {
    /// How the server says it, to members and to guests.
    #[must_use]
    pub fn of(code: Code) -> Self {
        match code {
            Code::Denied => Self::KeptOut,
            Code::NotFound | Code::Conflict => Self::Over,
            _ => Self::Failed,
        }
    }
}

/// `line` names one connection. News of an older one is ignored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Act {
    /// Ask for a ticket and give it to [`Scribe::ticket`].
    Ticket {
        line: u32,
        transcript: Id,
    },
    /// Open the socket, send [`hello`] first, and then only [`Act::Frame`].
    Open {
        line: u32,
        token: String,
    },
    Frame(Vec<u8>),
    /// Send [`END`] if the socket is open, and close it.
    Close,
    /// Whether to take sound from the microphone. What was taken and is no frame yet
    /// is thrown away.
    Listen(bool),
    /// Tell the server, until it has heard it. For `out: false` give its answer to
    /// [`Scribe::told`].
    Tell {
        transcript: Id,
        out: bool,
    },
}

pub const END: &str = r#"{"type":"end"}"#;

/// What a new socket says first.
#[must_use]
pub fn hello(token: &str) -> String {
    let hello = json!({"type": "auth", "token": token});
    serde_json::to_string(&hello).unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Line {
    None,
    /// Waits for a ticket or for the transcriber since then.
    Opening {
        since: u64,
    },
    Ready {
        since: u64,
    },
    Pause {
        until: u64,
    },
    Stopped(Stopped),
}

/// For how long a person has had the notice of a transcript in front of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Standing {
    since: Option<u64>,
}

impl Standing {
    /// Whether it has stood for long enough by now. It starts anew whenever it wasn't seen.
    pub fn has_stood(&mut self, seen: bool, now: u64) -> bool {
        if !seen {
            self.since = None;
            return false;
        }
        now >= *self.since.get_or_insert(now) + NOTICE_MS.unsigned_abs()
    }
}

/// Why a connection ended.
enum End {
    /// Nobody spoke for a minute.
    Idle,
    Lost,
    /// Too many streams, which can mean that two devices take turns.
    Conflict,
    Over,
    Stop(Stopped),
}

pub struct Scribe {
    chance: fn() -> f64,
    transcript: Option<Id>,
    /// Nothing is sent before the notice has stood.
    notice: Standing,
    noticed: bool,
    /// The transcript is over for this person, although the call still names it.
    over: bool,
    kept_out: bool,
    /// The server was asked to let them in again.
    returns: bool,
    /// The call hears them.
    heard: bool,
    listens: bool,
    line: Line,
    number: u32,
    failures: u32,
    conflicts: u32,
    frames: VecDeque<Vec<u8>>,
}

impl Scribe {
    /// `chance` gives numbers from 0 to below 1, so that many clients don't come back
    /// together.
    #[must_use]
    pub fn new(chance: fn() -> f64) -> Self {
        Self {
            chance,
            transcript: None,
            notice: Standing::default(),
            noticed: false,
            over: false,
            kept_out: false,
            returns: false,
            heard: false,
            listens: false,
            line: Line::None,
            number: 0,
            failures: 0,
            conflicts: 0,
            frames: VecDeque::new(),
        }
    }

    #[must_use]
    pub fn state(&self) -> Scribing {
        if self.transcript.is_none() || self.over {
            return Scribing::Off;
        }
        if self.kept_out {
            return Scribing::KeptOut;
        }
        if !self.noticed {
            return Scribing::Notice;
        }
        match self.line {
            Line::Stopped(why) => Scribing::Stopped(why),
            Line::Ready { .. } => Scribing::Ready,
            // Whoever is muted needs no connection.
            Line::None => Scribing::Ready,
            _ if self.failures > 0 => Scribing::Reconnecting,
            _ => Scribing::Connecting,
        }
    }

    /// The transcript that the call names now, and whether the call hears this person:
    /// connected, not muted, not deafened, and allowed to speak.
    pub fn look(&mut self, transcript: Option<&Id>, heard: bool, now: u64) -> Vec<Act> {
        let mut acts = vec![];
        if self.transcript.as_ref() != transcript {
            // Another transcript has a notice of its own, and asks everybody again.
            acts = self.close();
            self.transcript = transcript.cloned();
            (self.notice, self.noticed) = (Standing::default(), false);
            (self.over, self.kept_out, self.returns) = (false, false, false);
            (self.failures, self.conflicts) = (0, 0);
        }
        if heard != self.heard {
            self.heard = heard;
            self.frames.clear();
            // Unmuting takes the voice back from another device.
            if heard && self.line == Line::Stopped(Stopped::Elsewhere) {
                self.start_over();
            }
        }
        acts.extend(self.go_on(now));
        acts
    }

    /// The same as [`Session::sees`](crate::Session::sees). What goes to the transcriber
    /// waits for the notice in every call, whenever its transcript began.
    pub fn sees(&mut self, seen: bool, now: u64) -> Vec<Act> {
        if self.transcript.is_none() || self.noticed || !self.notice.has_stood(seen, now) {
            return vec![];
        }
        self.noticed = true;
        self.go_on(now)
    }

    /// Call it about once a second.
    pub fn tick(&mut self, now: u64) -> Vec<Act> {
        let mut acts = vec![];
        match self.line {
            Line::Opening { since } if now >= since + ATTEMPT_MS => {
                acts.push(Act::Close);
                self.ended(&End::Lost, 0, now);
            }
            Line::Pause { until } if now >= until => self.line = Line::None,
            _ => {}
        }
        acts.extend(self.go_on(now));
        acts
    }

    /// What the server answered to [`Act::Ticket`].
    pub fn ticket(&mut self, line: u32, answer: Result<String, Refusal>, now: u64) -> Vec<Act> {
        if line != self.number || !matches!(self.line, Line::Opening { .. }) {
            return vec![];
        }
        match answer {
            Ok(token) => return vec![Act::Open { line, token }],
            Err(Refusal::KeptOut) => {
                self.kept_out = true;
                self.line = Line::None;
            }
            Err(Refusal::Over) => self.ended(&End::Over, 0, now),
            Err(Refusal::Failed) => self.ended(&End::Lost, 0, now),
        }
        self.go_on(now)
    }

    /// A text of the transcriber.
    pub fn message(&mut self, line: u32, text: &str, now: u64) -> Vec<Act> {
        let ready = || {
            let message: Value = serde_json::from_str(text).ok()?;
            (message.get("type")?.as_str()? == "ready").then_some(())
        };
        if line != self.number || !matches!(self.line, Line::Opening { .. }) || ready().is_none() {
            return vec![];
        }
        self.line = Line::Ready { since: now };
        // Each leaves the queue once, whether it arrives or not.
        self.frames.drain(..).map(Act::Frame).collect()
    }

    /// The socket has closed with this code. 1006 says that it was lost.
    pub fn closed(&mut self, line: u32, code: u16, now: u64) -> Vec<Act> {
        let since = match self.line {
            _ if line != self.number => return vec![],
            Line::Ready { since } => since,
            Line::Opening { .. } => now,
            _ => return vec![],
        };
        let end = match code {
            1000 => End::Idle,
            4400 => End::Stop(Stopped::Rejected),
            // A newer connection took over. Coming back by ourselves would throw that
            // one out, and the two would never stop.
            4410 => End::Stop(Stopped::Elsewhere),
            4411 => End::Over,
            4429 => End::Conflict,
            4503 => End::Stop(Stopped::NoModel),
            _ => End::Lost,
        };
        self.ended(&end, now.saturating_sub(since), now);
        self.go_on(now)
    }

    /// The connection takes nothing any more, although nothing said that it is lost.
    pub fn stuck(&mut self, now: u64) -> Vec<Act> {
        self.closed(self.number, 1006, now)
    }

    /// The next 100 ms of the microphone.
    pub fn frame(&mut self, frame: Vec<u8>) -> Option<Act> {
        // One can be on its way while listening has ended.
        if !self.listens || frame.len() != FRAME_BYTES {
            return None;
        }
        if matches!(self.line, Line::Ready { .. }) {
            return Some(Act::Frame(frame));
        }
        self.frames.push_back(frame);
        if self.frames.len() > WAITING {
            self.frames.pop_front();
        }
        None
    }

    /// The microphone can't be read at all.
    pub fn unsupported(&mut self) -> Vec<Act> {
        let acts = self.close();
        self.line = Line::Stopped(Stopped::Unsupported);
        acts
    }

    /// The person keeps their voice out, or lets it in again.
    pub fn keep_out(&mut self, out: bool) -> Vec<Act> {
        let Some(transcript) = self.transcript.clone() else {
            return vec![];
        };
        if out == self.kept_out && !self.returns {
            return vec![];
        }
        // Out counts at once, and in only with the server's yes.
        let mut acts = if out { self.close() } else { vec![] };
        self.returns = !out;
        self.kept_out = true;
        acts.push(Act::Tell { transcript, out });
        acts
    }

    /// Whether the server has let them in again.
    pub fn told(&mut self, transcript: &Id, done: bool, now: u64) -> Vec<Act> {
        // They can have changed their mind since then.
        if self.transcript.as_ref() != Some(transcript) || !std::mem::take(&mut self.returns) {
            return vec![];
        }
        if done {
            self.kept_out = false;
            self.start_over();
        }
        self.go_on(now)
    }

    /// The server says how they have decided, perhaps on another device.
    pub fn decided(&mut self, out: bool, now: u64) -> Vec<Act> {
        if out == self.kept_out || self.returns {
            return vec![];
        }
        let mut acts = if out { self.close() } else { vec![] };
        self.kept_out = out;
        if !out {
            self.start_over();
        }
        acts.extend(self.go_on(now));
        acts
    }

    /// Tries again after [`Scribing::Stopped`].
    pub fn again(&mut self, now: u64) -> Vec<Act> {
        if matches!(self.line, Line::Stopped(_)) {
            self.start_over();
        }
        self.go_on(now)
    }

    fn start_over(&mut self) {
        (self.failures, self.conflicts) = (0, 0);
        self.line = Line::None;
        self.frames.clear();
    }

    /// Throws away what waits, and ends the connection.
    fn close(&mut self) -> Vec<Act> {
        let open = matches!(self.line, Line::Opening { .. } | Line::Ready { .. });
        self.frames.clear();
        self.line = Line::None;
        // Nothing that the old one still says counts.
        self.number += 1;
        let mut acts = vec![];
        if std::mem::take(&mut self.listens) {
            acts.push(Act::Listen(false));
        }
        if open {
            acts.push(Act::Close);
        }
        acts
    }

    /// Does what is due: listens only to somebody who may be written down, and
    /// connects only for somebody who is heard.
    fn go_on(&mut self, now: u64) -> Vec<Act> {
        let mut acts = vec![];
        let transcript = self.transcript.as_ref().filter(|_| {
            let is_wanted = !self.over && !self.kept_out && self.noticed;
            is_wanted && self.heard && !matches!(self.line, Line::Stopped(_))
        });
        let transcript = transcript.cloned();
        if transcript.is_some() != self.listens {
            self.listens = transcript.is_some();
            self.frames.clear();
            acts.push(Act::Listen(self.listens));
        }
        if let Some(transcript) = transcript.filter(|_| self.line == Line::None) {
            self.number += 1;
            self.line = Line::Opening { since: now };
            let line = self.number;
            acts.push(Act::Ticket { line, transcript });
        }
        acts
    }

    fn ended(&mut self, end: &End, lasted: u64, now: u64) {
        // News of it that is still on its way doesn't count.
        self.number += 1;
        if lasted >= HEALTHY_MS {
            (self.failures, self.conflicts) = (0, 0);
        }
        let stop = match end {
            End::Over => {
                self.over = true;
                self.line = Line::None;
                return;
            }
            End::Idle if lasted >= HEALTHY_MS => {
                self.line = Line::None;
                return;
            }
            End::Conflict => {
                self.conflicts += 1;
                (self.conflicts > MAX_CONFLICTS).then_some(Stopped::Elsewhere)
            }
            End::Stop(why) => Some(*why),
            End::Idle | End::Lost => None,
        };
        self.failures += 1;
        let stop = stop.or((self.failures > MAX_FAILURES).then_some(Stopped::Unreachable));
        self.line = match stop {
            Some(why) => Line::Stopped(why),
            None => Line::Pause {
                until: now + self.pause(),
            },
        };
    }

    /// One second, doubled up to 30, and then half of it to all of it.
    fn pause(&self) -> u64 {
        let full = (1_000_u64 << (self.failures - 1).min(5)).min(30_000);
        let half = full / 2;
        half + ((self.chance)() * half as f64) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTICE: u64 = NOTICE_MS.unsigned_abs();

    fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }

    fn sound(byte: u8) -> Vec<u8> {
        vec![byte; FRAME_BYTES]
    }

    fn ask(line: u32) -> Act {
        let transcript = id("t");
        Act::Ticket { line, transcript }
    }

    /// Somebody who is heard, just after the notice has stood.
    fn heard() -> Scribe {
        let mut scribe = Scribe::new(|| 0.0);
        assert_eq!(scribe.look(Some(&id("t")), true, 0), []);
        assert_eq!(scribe.state(), Scribing::Notice);
        assert_eq!(scribe.sees(true, 0), []);
        assert_eq!(scribe.sees(true, NOTICE - 1), []);
        assert_eq!(scribe.sees(true, NOTICE), [Act::Listen(true), ask(2)]);
        scribe
    }

    /// The same with an open connection.
    fn ready() -> Scribe {
        let mut scribe = heard();
        let token = "x".to_owned();
        let open = Act::Open {
            line: 2,
            token: token.clone(),
        };
        assert_eq!(scribe.ticket(2, Ok(token), NOTICE), [open]);
        assert_eq!(scribe.message(2, r#"{"type":"ready"}"#, NOTICE), []);
        assert_eq!(scribe.state(), Scribing::Ready);
        scribe
    }

    #[test]
    fn nothing_is_taken_before_the_notice_has_stood() {
        let mut scribe = Scribe::new(|| 0.0);
        assert_eq!(scribe.state(), Scribing::Off);
        scribe.look(Some(&id("t")), true, 0);
        assert_eq!(scribe.frame(sound(1)), None);
        // Whoever keeps out before that is never heard.
        let tell = Act::Tell {
            transcript: id("t"),
            out: true,
        };
        assert_eq!(scribe.keep_out(true), [tell]);
        scribe.sees(true, 0);
        assert_eq!(scribe.sees(true, NOTICE), []);
        assert_eq!(scribe.state(), Scribing::KeptOut);
    }

    #[test]
    fn only_a_notice_that_is_seen_without_a_break_counts() {
        let mut scribe = Scribe::new(|| 0.0);
        scribe.look(Some(&id("t")), true, 0);
        // The page is behind another one, or the bar isn't drawn yet.
        assert_eq!(scribe.tick(60_000), []);
        assert_eq!(scribe.sees(false, 60_000), []);
        assert_eq!(scribe.state(), Scribing::Notice);
        assert_eq!(scribe.sees(true, 61_000), []);
        // They look away just before it is over.
        assert_eq!(scribe.sees(false, 61_000 + NOTICE - 1), []);
        assert_eq!(scribe.sees(true, 61_000 + NOTICE), []);
        assert_eq!(scribe.sees(true, 61_000 + 2 * NOTICE - 1), []);
        let acts = scribe.sees(true, 61_000 + 2 * NOTICE);
        assert_eq!(acts, [Act::Listen(true), ask(2)]);
        // Once is enough for this transcript.
        assert_eq!(scribe.sees(false, 90_000), []);
        assert_ne!(scribe.state(), Scribing::Notice);
    }

    #[test]
    fn sound_waits_for_the_connection_and_is_sent_once() {
        let mut scribe = heard();
        for n in 0..WAITING + 3 {
            assert_eq!(scribe.frame(sound(n as u8)), None);
        }
        // No half frames.
        assert_eq!(scribe.frame(vec![0; 10]), None);
        scribe.ticket(2, Ok("x".into()), NOTICE);
        assert_eq!(scribe.message(2, r#"{"type":"other"}"#, NOTICE), []);
        let sent = scribe.message(2, r#"{"type":"ready"}"#, NOTICE);
        assert_eq!(sent.len(), WAITING);
        assert_eq!(sent[0], Act::Frame(sound(3)));
        assert_eq!(scribe.frame(sound(9)), Some(Act::Frame(sound(9))));
        assert_eq!(scribe.message(2, r#"{"type":"ready"}"#, NOTICE), []);
    }

    #[test]
    fn muting_counts_at_once_and_the_connection_stays() {
        let mut scribe = heard();
        scribe.frame(sound(1));
        assert_eq!(
            scribe.look(Some(&id("t")), false, NOTICE),
            [Act::Listen(false)]
        );
        // One was on its way.
        assert_eq!(scribe.frame(sound(2)), None);
        scribe.ticket(2, Ok("x".into()), NOTICE);
        assert_eq!(scribe.message(2, r#"{"type":"ready"}"#, NOTICE), []);
        let again = scribe.look(Some(&id("t")), true, NOTICE + 5);
        assert_eq!(again, [Act::Listen(true)]);
        assert_eq!(scribe.frame(sound(3)), Some(Act::Frame(sound(3))));
    }

    #[test]
    fn whoever_is_muted_needs_no_connection() {
        let mut scribe = Scribe::new(|| 0.0);
        scribe.look(Some(&id("t")), false, 0);
        scribe.sees(true, 0);
        assert_eq!(scribe.sees(true, NOTICE), []);
        assert_eq!(scribe.state(), Scribing::Ready);
        let acts = scribe.look(Some(&id("t")), true, NOTICE + 1);
        assert_eq!(acts, [Act::Listen(true), ask(2)]);
    }

    #[test]
    fn a_lost_connection_comes_back_later_and_later_and_then_not_at_all() {
        let mut scribe = heard();
        let (mut now, mut line) = (NOTICE, 2);
        for pause in [500, 1_000, 2_000, 4_000, 8_000, 15_000, 15_000, 15_000] {
            assert_eq!(scribe.ticket(line, Err(Refusal::Failed), now), []);
            assert_eq!(scribe.state(), Scribing::Reconnecting);
            assert_eq!(scribe.tick(now + pause - 1), []);
            now += pause;
            line += 2;
            assert_eq!(scribe.tick(now), [ask(line)]);
        }
        let last = scribe.ticket(line, Err(Refusal::Failed), now);
        assert_eq!(last, [Act::Listen(false)]);
        let stopped = Scribing::Stopped(Stopped::Unreachable);
        assert_eq!(scribe.state(), stopped);
        assert_eq!(scribe.tick(now + 60_000), []);
        let again = scribe.again(now + 60_000);
        assert!(matches!(again[..], [Act::Listen(true), Act::Ticket { .. }]));
    }

    #[test]
    fn a_good_connection_forgives_and_a_silent_one_is_given_up() {
        let mut scribe = heard();
        assert_eq!(scribe.tick(NOTICE + ATTEMPT_MS), [Act::Close]);
        let now = NOTICE + ATTEMPT_MS + 500;
        assert_eq!(scribe.tick(now), [ask(4)]);
        scribe.ticket(4, Ok("x".into()), now);
        scribe.message(4, r#"{"type":"ready"}"#, now);
        // The transcriber closes after a minute without a word.
        let later = now + 60_000;
        assert_eq!(scribe.closed(4, 1000, later), [ask(6)]);
        assert_eq!(scribe.state(), Scribing::Connecting);
    }

    #[test]
    fn another_device_isnt_thrown_out_again() {
        let mut scribe = ready();
        let stopped = Scribing::Stopped(Stopped::Elsewhere);
        assert_eq!(scribe.closed(2, 4410, NOTICE), [Act::Listen(false)]);
        assert_eq!(scribe.state(), stopped);
        assert_eq!(scribe.tick(NOTICE + 60_000), []);
        // Muting alone is nothing, and unmuting takes it back.
        assert_eq!(scribe.look(Some(&id("t")), false, NOTICE), []);
        let back = scribe.look(Some(&id("t")), true, NOTICE);
        assert!(matches!(back[..], [Act::Listen(true), Act::Ticket { .. }]));
    }

    #[test]
    fn keeping_out_closes_first_and_coming_back_waits_for_the_server() {
        let mut scribe = ready();
        let tell = |out| Act::Tell {
            transcript: id("t"),
            out,
        };
        let acts = scribe.keep_out(true);
        assert_eq!(acts, [Act::Listen(false), Act::Close, tell(true)]);
        assert_eq!(scribe.frame(sound(1)), None);
        assert_eq!(scribe.closed(2, 1006, NOTICE), []);
        assert_eq!(scribe.keep_out(false), [tell(false)]);
        assert_eq!(scribe.state(), Scribing::KeptOut);
        assert_eq!(scribe.told(&id("t"), false, NOTICE), []);
        assert_eq!(scribe.keep_out(false), [tell(false)]);
        let back = scribe.told(&id("t"), true, NOTICE);
        assert!(matches!(back[..], [Act::Listen(true), Act::Ticket { .. }]));
    }

    #[test]
    fn a_choice_that_was_taken_back_isnt_carried_out() {
        let mut scribe = ready();
        scribe.keep_out(true);
        scribe.keep_out(false);
        scribe.keep_out(true);
        assert_eq!(scribe.told(&id("t"), true, NOTICE), []);
        assert_eq!(scribe.state(), Scribing::KeptOut);
    }

    #[test]
    fn the_server_knows_who_keeps_out_and_when_it_is_over() {
        let mut scribe = heard();
        let out = scribe.ticket(2, Err(Refusal::KeptOut), NOTICE);
        assert_eq!(out, [Act::Listen(false)]);
        assert_eq!(scribe.state(), Scribing::KeptOut);
        let mut scribe = ready();
        assert_eq!(scribe.closed(2, 4411, NOTICE), [Act::Listen(false)]);
        assert_eq!(scribe.state(), Scribing::Off);
        // The next one asks everybody again.
        assert_eq!(scribe.look(Some(&id("u")), true, 50_000), []);
        assert_eq!(scribe.state(), Scribing::Notice);
        scribe.sees(true, 50_000);
        let acts = scribe.sees(true, 50_000 + NOTICE);
        assert!(matches!(acts[..], [Act::Listen(true), Act::Ticket { .. }]));
    }

    /// The page of a guest can be behind, and the call has another transcript by then.
    #[test]
    fn a_ticket_for_one_transcript_sends_nothing_to_the_next() {
        // The server refuses it, and this page hears only later why.
        let mut scribe = heard();
        scribe.frame(sound(1));
        let over = scribe.ticket(2, Err(Refusal::Over), NOTICE);
        assert_eq!(over, [Act::Listen(false)]);
        assert_eq!(scribe.tick(NOTICE + 60_000), []);
        assert_eq!(scribe.look(Some(&id("t")), true, 70_000), []);
        assert_eq!(scribe.look(Some(&id("u")), true, 80_000), []);
        assert_eq!(scribe.state(), Scribing::Notice);

        // It gave one, and the page hears of the other transcript before that.
        let mut scribe = heard();
        let acts = scribe.look(Some(&id("u")), true, NOTICE);
        assert_eq!(acts, [Act::Listen(false), Act::Close]);
        assert_eq!(scribe.ticket(2, Ok("x".into()), NOTICE), []);
        assert_eq!(scribe.state(), Scribing::Notice);
        scribe.sees(true, NOTICE);
        let acts = scribe.sees(true, 2 * NOTICE);
        let is_new =
            |act: &Act| matches!(act, Act::Ticket { transcript, .. } if *transcript == id("u"));
        assert!(acts.iter().any(is_new), "{acts:?}");
    }

    #[test]
    fn the_end_of_a_transcript_throws_away_what_waits() {
        let mut scribe = ready();
        let acts = scribe.look(None, true, NOTICE);
        assert_eq!(acts, [Act::Listen(false), Act::Close]);
        assert_eq!(scribe.frame(sound(1)), None);
        assert_eq!(scribe.state(), Scribing::Off);
    }

    #[test]
    fn the_first_words_have_the_form_that_the_transcriber_reads() {
        let hello: Value = serde_json::from_str(&hello("a\"b")).unwrap();
        assert_eq!(hello, json!({"type": "auth", "token": "a\"b"}));
    }
}
