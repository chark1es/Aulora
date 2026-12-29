//! When to ask, when to load and when somebody may restart. It has no clock and does nothing
//! by itself: an app carries out each [`Order`], and says what came of it.
use crate::{Done, Event, Offer, Problem};
use aulora_api_client::Origin;
use std::collections::BTreeMap;

const MINUTE: i64 = 60_000;
/// As 1.x does.
const EVERY: i64 = 6 * 60 * MINUTE;
/// Around that, so that not everybody asks at once.
const SPREAD: i64 = 30 * MINUTE;
/// After a computer was offline.
const AGAIN: i64 = 15 * MINUTE;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Order {
    /// Asks the feed.
    Ask,
    /// Loads this and checks its signature.
    Load(Offer),
    /// Puts it in the place of the app.
    Install(Offer),
    /// Looks whether these servers want a newer app.
    Look(Vec<Origin>),
}

/// Where the update is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Idle,
    Asking,
    /// There is a newer version, and nobody loads it yet.
    Found,
    /// How far it is, in percent.
    Loading(Option<u8>),
    /// It is here and good. It waits for somebody to agree.
    Ready,
    Installing,
    /// It is in its place, and the app only has to start again.
    Installed,
}

#[derive(Default)]
pub struct Updates {
    phase: Phase,
    offer: Option<Offer>,
    problem: Option<Problem>,
    /// When the feed answered last, and when to ask again.
    asked_at: Option<i64>,
    next_at: i64,
    done: Option<Done>,
    /// Somebody was told of this offer.
    told: bool,
    /// Which servers want a newer app.
    wanted: BTreeMap<String, String>,
}

impl Updates {
    pub fn phase(&self) -> Phase {
        self.phase
    }
    pub fn offer(&self) -> Option<&Offer> {
        self.offer.as_ref()
    }
    pub fn problem(&self) -> Option<&Problem> {
        self.problem.as_ref()
    }
    pub fn asked_at(&self) -> Option<i64> {
        self.asked_at
    }
    /// Each server's address, and the oldest version that it takes.
    pub fn wanted(&self) -> impl Iterator<Item = (&str, &str)> {
        self.wanted.iter().map(|(at, version)| (&**at, &**version))
    }

    fn is_busy(&self) -> bool {
        use Phase::*;
        matches!(self.phase, Asking | Loading(_) | Installing | Installed)
    }

    /// Call it now and then. `chance` is any number.
    pub fn tick(&mut self, now: i64, chance: u64) -> Option<Order> {
        (now >= self.next_at).then(|| self.ask(now, chance))?
    }

    /// Somebody wants to know now, or it is time.
    pub fn ask(&mut self, now: i64, chance: u64) -> Option<Order> {
        if self.is_busy() {
            return None;
        }
        self.next_at = now + EVERY - SPREAD + (chance % (2 * SPREAD as u64)) as i64;
        // One that is here already stays good until there is another.
        if self.phase != Phase::Ready {
            self.phase = Phase::Asking;
            self.problem = None;
        }
        Some(Order::Ask)
    }

    /// Somebody wants to have it now, although it costs data or battery.
    pub fn load(&mut self) -> Option<Order> {
        let offer = self.offer.clone()?;
        (self.phase == Phase::Found).then(|| {
            self.phase = Phase::Loading(None);
            self.problem = None;
            Order::Load(offer)
        })
    }

    /// Somebody agreed to restart for this version. The app has made sure that nothing is lost and
    /// that no call goes on. Nothing if another one has come since they were asked.
    pub fn install(&mut self, version: &str) -> Option<Order> {
        let offer = self.offer.clone()?;
        let is_same = offer.version.to_string() == version;
        (is_same && self.phase == Phase::Ready).then(|| {
            self.phase = Phase::Installing;
            self.problem = None;
            Order::Install(offer)
        })
    }

    /// `spare` says whether this computer has data and battery for something that nobody
    /// asked for.
    pub fn handle(&mut self, event: Event, now: i64, spare: bool) -> Option<Order> {
        match event {
            Event::Answered(answer) => return self.answered(answer, now, spare),
            Event::Moved(percent) => {
                if let Phase::Loading(far) = &mut self.phase {
                    *far = percent;
                }
            }
            Event::Loaded(Ok(())) => {
                self.phase = Phase::Ready;
                self.told = false;
            }
            Event::Loaded(Err(problem)) => {
                self.phase = Phase::Found;
                self.problem = Some(problem);
            }
            Event::Installed(Ok(done)) => {
                self.phase = Phase::Installed;
                self.done = Some(done);
            }
            Event::Installed(Err(problem)) => {
                // One that was changed on this disk is gone, and has to come again.
                self.phase = match problem {
                    Problem::Forged | Problem::Unwritable(_) => Phase::Found,
                    _ => Phase::Ready,
                };
                self.problem = Some(problem);
            }
            Event::Looked { server, minimum } => {
                let server = server.as_str().to_owned();
                if let Some(minimum) = minimum {
                    let known = self.wanted.insert(server, minimum.clone());
                    // It may be out since the last time.
                    if known != Some(minimum) {
                        self.next_at = self.next_at.min(now);
                    }
                } else {
                    self.wanted.remove(&server);
                }
            }
        }
        None
    }

    fn answered(
        &mut self,
        answer: Result<Option<Offer>, Problem>,
        now: i64,
        spare: bool,
    ) -> Option<Order> {
        let ready = self.phase == Phase::Ready;
        match answer {
            Ok(None) => {
                self.asked_at = Some(now);
                if !ready {
                    self.phase = Phase::Idle;
                    self.offer = None;
                }
                None
            }
            Ok(Some(offer)) => {
                self.asked_at = Some(now);
                let same = self.offer.as_ref() == Some(&offer);
                if ready && same {
                    return None;
                }
                // The next one is worth another word.
                self.told &= same;
                self.offer = Some(offer);
                self.phase = Phase::Found;
                if spare { self.load() } else { None }
            }
            Err(problem) => {
                if problem == Problem::Offline {
                    self.next_at = self.next_at.min(now + AGAIN);
                }
                if !ready {
                    // One that was found before is still there.
                    self.phase = if self.offer.is_some() {
                        Phase::Found
                    } else {
                        Phase::Idle
                    };
                    self.problem = Some(problem);
                }
                None
            }
        }
    }

    /// What to do now that it is installed, once.
    pub fn take_done(&mut self) -> Option<Done> {
        self.done.take()
    }

    /// The version to tell somebody about, once for each: it is ready, or can be loaded.
    pub fn take_news(&mut self) -> Option<(Phase, String)> {
        let news = matches!(self.phase, Phase::Found | Phase::Ready) && self.problem.is_none();
        if !news || self.told {
            return None;
        }
        self.told = true;
        let offer = self.offer.as_ref()?;
        Some((self.phase, offer.version.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Package, Version};

    fn offer(version: &str) -> Offer {
        Offer {
            version: Version::parse(version).unwrap(),
            notes: String::new(),
            package: Package {
                url: "https://a.test/a".into(),
                signature: version.into(),
            },
        }
    }

    fn ready() -> Updates {
        let mut updates = Updates::default();
        assert_eq!(updates.tick(0, 0), Some(Order::Ask));
        let one = offer("2.0.1");
        let next = updates.handle(Event::Answered(Ok(Some(one.clone()))), 1, true);
        assert_eq!(next, Some(Order::Load(one)));
        updates.handle(Event::Moved(Some(40)), 2, true);
        assert_eq!(updates.phase(), Phase::Loading(Some(40)));
        updates.handle(Event::Loaded(Ok(())), 3, true);
        assert_eq!(updates.phase(), Phase::Ready);
        updates
    }

    #[test]
    fn it_asks_at_the_start_and_about_every_six_hours() {
        for chance in [0, 1, u64::MAX] {
            let mut updates = Updates::default();
            assert_eq!(updates.tick(0, chance), Some(Order::Ask));
            assert_eq!(updates.tick(0, chance), None, "it is asking already");
            updates.handle(Event::Answered(Ok(None)), 1, true);
            assert_eq!(updates.phase(), Phase::Idle);
            assert_eq!(updates.tick(EVERY - SPREAD - 1, chance), None);
            assert_eq!(updates.tick(EVERY + SPREAD, chance), Some(Order::Ask));
        }
    }

    #[test]
    fn a_computer_that_was_offline_asks_again_soon() {
        let mut updates = Updates::default();
        updates.tick(0, 0);
        updates.handle(Event::Answered(Err(Problem::Offline)), 0, true);
        assert_eq!(updates.problem(), Some(&Problem::Offline));
        assert_eq!(updates.asked_at(), None);
        assert_eq!(updates.tick(AGAIN - 1, 0), None);
        assert_eq!(updates.tick(AGAIN, 0), Some(Order::Ask));
        assert_eq!(updates.problem(), None);
    }

    #[test]
    fn it_loads_by_itself_only_if_that_costs_nothing() {
        let mut updates = Updates::default();
        updates.tick(0, 0);
        let found = Event::Answered(Ok(Some(offer("2.0.1"))));
        assert_eq!(updates.handle(found, 1, false), None);
        assert_eq!(
            updates.take_news(),
            Some((Phase::Found, "2.0.1".to_owned()))
        );
        assert_eq!(updates.load(), Some(Order::Load(offer("2.0.1"))));
        assert_eq!(updates.load(), None);
        updates.handle(Event::Loaded(Ok(())), 2, false);
        // Now it is worth another word.
        assert_eq!(
            updates.take_news(),
            Some((Phase::Ready, "2.0.1".to_owned()))
        );
        assert_eq!(updates.take_news(), None);
    }

    #[test]
    fn nothing_is_installed_before_somebody_agrees() {
        let mut updates = ready();
        assert_eq!(
            updates.install("2.0.1"),
            Some(Order::Install(offer("2.0.1")))
        );
        assert_eq!(updates.install("2.0.1"), None);
        assert_eq!(updates.tick(i64::MAX / 2, 0), None);
        updates.handle(Event::Installed(Ok(Done::Quit)), 4, true);
        assert_eq!(updates.take_done(), Some(Done::Quit));
        assert_eq!(updates.take_done(), None);
    }

    #[test]
    fn after_a_failure_somebody_can_try_again() {
        let mut updates = ready();
        updates.install("2.0.1");
        updates.handle(Event::Installed(Err(Problem::Declined)), 4, true);
        assert_eq!(updates.phase(), Phase::Ready);
        assert_eq!(updates.problem(), Some(&Problem::Declined));
        assert!(updates.install("2.0.1").is_some());
        // This file is gone.
        updates.handle(Event::Installed(Err(Problem::Forged)), 5, true);
        assert_eq!(updates.phase(), Phase::Found);
        assert!(updates.load().is_some());
        updates.handle(Event::Loaded(Err(Problem::Offline)), 6, true);
        assert_eq!(updates.phase(), Phase::Found);
        assert!(updates.load().is_some());
    }

    #[test]
    fn a_ready_update_stays_ready_until_there_is_a_newer_one() {
        let mut updates = ready();
        updates.take_news();
        for answer in [Ok(Some(offer("2.0.1"))), Ok(None), Err(Problem::Offline)] {
            assert_eq!(updates.ask(10, 0), Some(Order::Ask));
            assert_eq!(updates.handle(Event::Answered(answer), 11, true), None);
            assert_eq!(updates.phase(), Phase::Ready);
            assert_eq!(updates.problem(), None);
            assert_eq!(updates.take_news(), None);
        }
        let next = Event::Answered(Ok(Some(offer("2.0.2"))));
        let next = updates.handle(next, 12, true);
        assert_eq!(next, Some(Order::Load(offer("2.0.2"))));
        updates.handle(Event::Loaded(Ok(())), 13, true);
        assert_eq!(updates.take_news().unwrap().1, "2.0.2");
        // Whoever agreed to the first one gets no other.
        assert_eq!(updates.install("2.0.1"), None);
        assert!(updates.install("2.0.2").is_some());
    }

    #[test]
    fn a_server_that_wants_a_newer_app_makes_it_ask_at_once() {
        let mut updates = Updates::default();
        updates.tick(0, 0);
        updates.handle(Event::Answered(Ok(None)), 1, true);
        let looked = |minimum: Option<&str>| Event::Looked {
            server: Origin::parse("chat.example.com").unwrap(),
            minimum: minimum.map(str::to_owned),
        };
        updates.handle(looked(Some("2.1.0")), 2, true);
        assert_eq!(updates.tick(2, 0), Some(Order::Ask));
        updates.handle(Event::Answered(Ok(None)), 3, true);
        // Not again and again.
        updates.handle(looked(Some("2.1.0")), 4, true);
        assert_eq!(updates.tick(4, 0), None);
        let all: Vec<_> = updates.wanted().collect();
        assert_eq!(all, [("https://chat.example.com", "2.1.0")]);
        updates.handle(looked(None), 5, true);
        assert_eq!(updates.wanted().count(), 0);
    }
}
