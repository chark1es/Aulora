//! When to connect, to go on where it broke, to begin again and to give up.
//!
//! It knows no browser. The engine tells it what happened and at which time, in
//! milliseconds, and does what it answers.
use crate::signal::{After, Leave};

/// How long each step may take.
const GRANT: f64 = 15_000.0;
const SIGNAL: f64 = 10_000.0;
const MEDIA: f64 = 15_000.0;
/// A connection that the browser calls interrupted often comes back by itself.
const INTERRUPTED: f64 = 5_000.0;
/// How long the first connection and a lost one are tried for.
const FIRST: f64 = 30_000.0;
const AGAIN: f64 = 90_000.0;
/// How long an answer may take when there is reason to doubt the connection.
const DOUBT: f64 = 3_000.0;
/// A clock that didn't tick for so long was asleep.
const ASLEEP: f64 = 5_000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Connecting,
    Connected,
    /// The connection is gone, but the seat and everybody's tracks aren't.
    Resuming,
    /// Everything is built again.
    Restarting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    Left,
    Removed,
    /// The same person joined somewhere else.
    Displaced,
    /// The call itself ended.
    Closed,
    /// The page or the server gives no new grant.
    Refused,
    /// It couldn't be reached for too long.
    Lost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    /// Ask the page for a new grant. Every connection needs its own.
    AskGrant,
    Open {
        resume: bool,
    },
    Hangup,
    Ping,
    Tell(State),
    End(Over),
}

/// How the peer connections are, taken together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    Up,
    /// On its way. This is no reason to do anything.
    Pending,
    Interrupted,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Step {
    Idle,
    Grant,
    Signal,
    Media,
    Live,
    Wait { until: f64 },
    Over,
}

pub struct Plan {
    step: Step,
    since: f64,
    /// When it last worked, or began.
    trouble: f64,
    patience: f64,
    resume: bool,
    tries: u32,
    told: Option<State>,
    heard: f64,
    pinged: f64,
    ticked: f64,
    interrupted: Option<f64>,
    silence: f64,
    interval: f64,
    seed: u32,
}

impl Plan {
    /// `seed` spreads the attempts of many people after an outage.
    #[must_use]
    pub fn new(seed: u32) -> Self {
        Self {
            step: Step::Idle,
            since: 0.0,
            trouble: 0.0,
            patience: FIRST,
            resume: false,
            tries: 0,
            told: None,
            heard: 0.0,
            pinged: 0.0,
            ticked: 0.0,
            interrupted: None,
            silence: 15_000.0,
            interval: 5_000.0,
            seed,
        }
    }

    #[must_use]
    pub fn is_live(&self) -> bool {
        self.step == Step::Live
    }

    fn go(&mut self, step: Step, now: f64) {
        self.step = step;
        self.since = now;
    }

    fn tell(&mut self, state: State, todo: &mut Vec<Do>) {
        if self.told.replace(state) != Some(state) {
            todo.push(Do::Tell(state));
        }
    }

    fn end(&mut self, over: Over) -> Vec<Do> {
        if self.step == Step::Over {
            return Vec::new();
        }
        self.step = Step::Over;
        vec![Do::Hangup, Do::End(over)]
    }

    pub fn start(&mut self, now: f64) -> Vec<Do> {
        if self.step != Step::Idle {
            return Vec::new();
        }
        self.trouble = now;
        self.ticked = now;
        self.go(Step::Grant, now);
        let mut todo = Vec::new();
        self.tell(State::Connecting, &mut todo);
        todo.push(Do::AskGrant);
        todo
    }

    pub fn granted(&mut self, now: f64) -> Vec<Do> {
        if self.step != Step::Grant {
            return Vec::new();
        }
        self.go(Step::Signal, now);
        vec![Do::Open {
            resume: self.resume,
        }]
    }

    pub fn refused(&mut self) -> Vec<Do> {
        self.end(Over::Refused)
    }

    pub fn left(&mut self) -> Vec<Do> {
        self.end(Over::Left)
    }

    /// The server let us in, or lets us go on. Seconds, 0 if it didn't say.
    pub fn signalled(&mut self, now: f64, silence: u32, interval: u32) {
        if self.step != Step::Signal {
            return;
        }
        if silence > 0 && interval > 0 {
            self.silence = f64::from(silence) * 1_000.0;
            self.interval = f64::from(interval) * 1_000.0;
        }
        self.go(Step::Media, now);
        self.heard = now;
        self.pinged = now;
        self.interrupted = None;
    }

    pub fn heard(&mut self, now: f64) {
        self.heard = now;
    }

    pub fn media(&mut self, now: f64, health: Health) -> Vec<Do> {
        match (self.step, health) {
            // After a resume the browser still shows the old failure for a
            // moment, so here only the time decides.
            (Step::Media, Health::Up) => {
                self.go(Step::Live, now);
                self.tries = 0;
                self.resume = true;
                self.patience = AGAIN;
                self.interrupted = None;
                let mut todo = Vec::new();
                self.tell(State::Connected, &mut todo);
                todo
            }
            (Step::Live, Health::Up) => {
                self.interrupted = None;
                Vec::new()
            }
            (Step::Live, Health::Failed) => self.lost(now, true),
            (Step::Live, Health::Interrupted) => {
                let since = *self.interrupted.get_or_insert(now);
                if now - since >= INTERRUPTED {
                    self.lost(now, true)
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        }
    }

    /// A connection that worked is gone.
    fn lost(&mut self, now: f64, resume: bool) -> Vec<Do> {
        self.trouble = now;
        self.tries = 0;
        self.resume = resume;
        self.go(Step::Grant, now);
        let mut todo = vec![Do::Hangup];
        self.tell(
            if resume {
                State::Resuming
            } else {
                State::Restarting
            },
            &mut todo,
        );
        todo.push(Do::AskGrant);
        todo
    }

    /// An attempt came to nothing.
    fn failed(&mut self, now: f64) -> Vec<Do> {
        if now - self.trouble >= self.patience {
            return self.end(Over::Lost);
        }
        if self.step == Step::Media {
            self.resume = false;
        }
        self.tries += 1;
        let pause = [300.0, 1_000.0, 2_000.0, 4_000.0]
            .get(self.tries as usize - 1)
            .copied()
            .unwrap_or(6_000.0);
        self.seed = self
            .seed
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        let spread = 1.0 + f64::from(self.seed >> 16) / 131_072.0;
        self.go(
            Step::Wait {
                until: now + pause * spread,
            },
            now,
        );
        let mut todo = vec![Do::Hangup];
        if !self.resume && self.told != Some(State::Connecting) {
            self.tell(State::Restarting, &mut todo);
        }
        todo
    }

    /// The signalling connection closed.
    pub fn closed(&mut self, now: f64) -> Vec<Do> {
        match self.step {
            Step::Live => self.lost(now, true),
            Step::Signal | Step::Media => self.failed(now),
            _ => Vec::new(),
        }
    }

    /// The browser can't go on with these peer connections.
    pub fn broken(&mut self, now: f64) -> Vec<Do> {
        match self.step {
            Step::Live => self.lost(now, false),
            Step::Media => self.failed(now),
            _ => Vec::new(),
        }
    }

    /// The server hung up and said why.
    pub fn leave(&mut self, now: f64, leave: Leave) -> Vec<Do> {
        let over = match (leave.after, leave.reason) {
            // These are final, whatever else the server says.
            (_, 2) => Some(Over::Displaced),
            (_, 4) => Some(Over::Removed),
            (_, 5 | 10) => Some(Over::Closed),
            (After::Nothing, 1) => Some(Over::Left),
            _ => None,
        };
        if let Some(over) = over {
            return self.end(over);
        }
        let resume = leave.after == After::Resume;
        match self.step {
            Step::Live => self.lost(now, resume),
            Step::Signal | Step::Media => {
                self.resume &= resume;
                self.failed(now)
            }
            _ => Vec::new(),
        }
    }

    /// The network came back, or something else says to look at once.
    pub fn look(&mut self, now: f64) -> Vec<Do> {
        match self.step {
            Step::Wait { .. } => self.ask(now),
            Step::Live => {
                self.pinged = now;
                self.heard = self.heard.min(now - self.silence + DOUBT);
                vec![Do::Ping]
            }
            _ => Vec::new(),
        }
    }

    fn ask(&mut self, now: f64) -> Vec<Do> {
        self.go(Step::Grant, now);
        vec![Do::AskGrant]
    }

    pub fn tick(&mut self, now: f64) -> Vec<Do> {
        let asleep = now - self.ticked > ASLEEP;
        self.ticked = now;
        let took = now - self.since;
        match self.step {
            Step::Grant if took >= GRANT => self.failed(now),
            Step::Signal if took >= SIGNAL => self.failed(now),
            Step::Media if took >= MEDIA => self.failed(now),
            Step::Wait { until } if now >= until => self.ask(now),
            Step::Live if asleep => {
                // Nothing was heard because nobody listened.
                self.heard = now;
                self.look(now)
            }
            Step::Live if now - self.heard >= self.silence => self.lost(now, true),
            Step::Live if now - self.pinged >= self.interval => {
                self.pinged = now;
                vec![Do::Ping]
            }
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASK: Do = Do::AskGrant;

    fn live(now: f64) -> Plan {
        let mut plan = Plan::new(1);
        assert_eq!(plan.start(now), [Do::Tell(State::Connecting), ASK]);
        assert_eq!(plan.granted(now), [Do::Open { resume: false }]);
        plan.signalled(now, 15, 5);
        assert_eq!(plan.media(now, Health::Up), [Do::Tell(State::Connected)]);
        plan
    }

    /// Lets time pass as the browser's clock does, until something is to be done.
    fn wait(plan: &mut Plan, now: &mut f64, most: f64) -> Vec<Do> {
        let end = *now + most;
        while *now < end {
            *now += 500.0;
            let todo = plan.tick(*now);
            if !todo.is_empty() && todo != [Do::Ping] {
                return todo;
            }
        }
        Vec::new()
    }

    #[test]
    fn a_lost_connection_goes_on_where_it_broke_with_a_new_grant() {
        let mut plan = live(0.0);
        assert_eq!(
            plan.closed(100.0),
            [Do::Hangup, Do::Tell(State::Resuming), ASK]
        );
        assert_eq!(plan.granted(200.0), [Do::Open { resume: true }]);
        plan.signalled(300.0, 0, 0);
        assert_eq!(plan.media(300.0, Health::Up), [Do::Tell(State::Connected)]);
    }

    #[test]
    fn everything_is_built_again_when_the_server_does_not_know_us_any_more() {
        let mut plan = live(0.0);
        plan.closed(100.0);
        plan.granted(200.0);
        let leave = Leave {
            after: After::Restart,
            reason: 6,
        };
        assert_eq!(
            plan.leave(300.0, leave),
            [Do::Hangup, Do::Tell(State::Restarting)]
        );
        let mut now = 300.0;
        assert_eq!(wait(&mut plan, &mut now, 2_000.0), [ASK]);
        assert_eq!(plan.granted(now), [Do::Open { resume: false }]);
    }

    #[test]
    fn a_resume_whose_media_never_comes_back_is_followed_by_a_restart() {
        let mut plan = live(0.0);
        let mut now = 100.0;
        plan.closed(now);
        plan.granted(now);
        plan.signalled(now, 0, 0);
        assert_eq!(
            plan.media(now, Health::Failed),
            [],
            "the browser's old state"
        );
        assert_eq!(
            wait(&mut plan, &mut now, 20_000.0),
            [Do::Hangup, Do::Tell(State::Restarting)]
        );
        assert_eq!(wait(&mut plan, &mut now, 2_000.0), [ASK]);
        assert_eq!(plan.granted(now), [Do::Open { resume: false }]);
    }

    #[test]
    fn a_server_that_cannot_be_reached_is_tried_less_and_less_and_then_given_up() {
        let mut plan = live(0.0);
        let mut now = 0.0;
        assert_eq!(plan.closed(now).last(), Some(&ASK));
        let (mut tries, mut last, mut pauses) = (0, now, Vec::new());
        loop {
            assert_eq!(plan.granted(now), [Do::Open { resume: true }]);
            let todo = plan.closed(now);
            if todo.contains(&Do::End(Over::Lost)) {
                break;
            }
            assert_eq!(todo, [Do::Hangup]);
            assert_eq!(wait(&mut plan, &mut now, 20_000.0), [ASK]);
            pauses.push(now - last);
            last = now;
            tries += 1;
        }
        assert!((8..30).contains(&tries), "{tries} attempts");
        assert!(pauses[0] <= 1_000.0);
        assert!(pauses.iter().all(|pause| *pause <= 10_000.0));
        assert!(
            (AGAIN..AGAIN + 15_000.0).contains(&now),
            "given up after {now}"
        );
        assert_eq!(plan.tick(now + 1_000.0), []);
        assert_eq!(plan.closed(now), []);
    }

    #[test]
    fn a_first_connection_that_never_works_is_given_up_sooner() {
        let mut plan = Plan::new(1);
        let mut now = 0.0;
        plan.start(now);
        plan.granted(now);
        while !plan.closed(now).contains(&Do::End(Over::Lost)) {
            assert_eq!(wait(&mut plan, &mut now, 20_000.0), [ASK]);
            assert_eq!(plan.granted(now), [Do::Open { resume: false }]);
            assert!(now < FIRST + 15_000.0);
        }
        assert!(now >= FIRST);
    }

    #[test]
    fn final_answers_end_the_call_at_every_step() {
        for (reason, over) in [
            (2, Over::Displaced),
            (4, Over::Removed),
            (5, Over::Closed),
            (10, Over::Closed),
        ] {
            for after in [After::Nothing, After::Resume, After::Restart] {
                let leave = Leave { after, reason };
                assert_eq!(live(0.0).leave(1.0, leave), [Do::Hangup, Do::End(over)]);
                let mut plan = live(0.0);
                plan.closed(1.0);
                plan.granted(2.0);
                assert_eq!(plan.leave(3.0, leave), [Do::Hangup, Do::End(over)]);
                assert_eq!(plan.leave(4.0, leave), [], "only once");
                assert_eq!(plan.look(5.0), []);
            }
        }
    }

    #[test]
    fn a_server_that_goes_down_is_not_the_end() {
        // It says so without saying what to do.
        let leave = Leave {
            after: After::Nothing,
            reason: 3,
        };
        assert_eq!(
            live(0.0).leave(1.0, leave),
            [Do::Hangup, Do::Tell(State::Restarting), ASK]
        );
    }

    #[test]
    fn no_grant_means_no_more_attempts() {
        let mut plan = live(0.0);
        plan.closed(1.0);
        assert_eq!(plan.refused(), [Do::Hangup, Do::End(Over::Refused)]);
        assert_eq!(plan.granted(2.0), [], "too late");
    }

    #[test]
    fn a_page_that_never_answers_does_not_hold_it_up() {
        let mut plan = live(0.0);
        let mut now = 0.0;
        plan.closed(now);
        assert_eq!(wait(&mut plan, &mut now, 20_000.0), [Do::Hangup]);
        assert_eq!(plan.granted(now), [], "a grant for an attempt that is over");
        assert_eq!(wait(&mut plan, &mut now, 2_000.0), [ASK]);
    }

    #[test]
    fn silence_is_noticed_and_pings_go_out() {
        let mut plan = live(0.0);
        let (mut pings, mut now) = (0, 0.0);
        while now < 60_000.0 {
            now += 500.0;
            let todo = plan.tick(now);
            if todo == [Do::Ping] {
                pings += 1;
                plan.heard(now + 40.0);
            } else {
                assert_eq!(todo, []);
            }
        }
        assert_eq!(pings, 12);
        assert_eq!(
            wait(&mut plan, &mut now, 20_000.0),
            [Do::Hangup, Do::Tell(State::Resuming), ASK]
        );
    }

    #[test]
    fn a_page_that_slept_asks_before_it_gives_up() {
        let mut plan = live(0.0);
        plan.tick(500.0);
        assert_eq!(plan.tick(60_000.0), [Do::Ping]);
        plan.heard(60_100.0);
        assert_eq!(plan.tick(60_500.0), []);
        // Without an answer it is over soon.
        assert_eq!(plan.tick(120_000.0), [Do::Ping]);
        let mut now = 120_000.0;
        assert_eq!(wait(&mut plan, &mut now, DOUBT)[0], Do::Hangup);
    }

    #[test]
    fn an_interruption_gets_time_and_a_failure_does_not() {
        let mut plan = live(0.0);
        assert_eq!(plan.media(1_000.0, Health::Interrupted), []);
        assert_eq!(plan.media(2_000.0, Health::Up), []);
        assert_eq!(plan.media(7_000.0, Health::Interrupted), [], "a new one");
        assert_eq!(plan.media(11_900.0, Health::Interrupted), []);
        assert_eq!(
            plan.media(12_000.0, Health::Interrupted)[1],
            Do::Tell(State::Resuming)
        );
        assert_eq!(
            live(0.0).media(1.0, Health::Failed)[1],
            Do::Tell(State::Resuming)
        );
    }

    #[test]
    fn the_network_coming_back_ends_the_pause() {
        let mut plan = live(0.0);
        plan.closed(0.0);
        plan.granted(0.0);
        plan.closed(0.0);
        assert_eq!(plan.look(1.0), [ASK]);
        assert_eq!(plan.look(2.0), [], "already asked");
        assert_eq!(live(0.0).look(1.0), [Do::Ping]);
    }

    #[test]
    fn many_people_do_not_come_back_at_the_same_moment() {
        let pause = |seed| {
            let mut plan = live(0.0);
            plan.seed = seed;
            plan.closed(0.0);
            plan.granted(0.0);
            plan.closed(0.0);
            let Step::Wait { until } = plan.step else {
                panic!("a pause")
            };
            until
        };
        let pauses: Vec<f64> = (0..50).map(|seed| pause(seed * 7_919)).collect();
        assert!(pauses.iter().all(|pause| (300.0..=450.0).contains(pause)));
        let least = pauses.iter().copied().fold(f64::MAX, f64::min);
        let most = pauses.iter().copied().fold(0.0, f64::max);
        assert!(most - least > 100.0, "{least} to {most}");
    }
}
