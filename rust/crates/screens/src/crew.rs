//! A few threads for work of which there can be very much at once, such as copying all the files
//! that somebody picked for Drive. Each piece can hold a file of another app open, and that app can
//! hang. Then the others don't wait for it, and there still are only so many threads.

use std::{
    collections::{BTreeMap, VecDeque},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

/// So many pieces that don't move are left alone beside the others. While there are more, nothing
/// new begins.
const MOST_BESIDE: usize = 8;
/// Another app may load all of a file before it opens it, and says nothing meanwhile. So that may
/// take so many times as long as anything else, but it doesn't hold up the others either.
const OPENS: u32 = 5;

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Beat {
    at: Instant,
    /// Nothing has come yet.
    is_opening: bool,
    /// Nobody waits for it any more.
    is_over: bool,
}

/// How a piece of work says that it gets on.
#[derive(Clone)]
pub(crate) struct Pulse(Arc<Mutex<Beat>>);

impl Pulse {
    fn new() -> Self {
        Self(Arc::new(Mutex::new(Beat {
            at: Instant::now(),
            is_opening: true,
            is_over: false,
        })))
    }

    fn begins(&self) {
        lock(&self.0).at = Instant::now();
    }

    /// More of it has come. False if nobody waits for it any more.
    pub fn moves(&self) -> bool {
        let mut beat = lock(&self.0);
        beat.at = Instant::now();
        beat.is_opening = false;
        !beat.is_over
    }

    fn ends(&self) {
        lock(&self.0).is_over = true;
    }

    /// For how long it hasn't moved, and whether it is still being opened.
    fn still(&self) -> (Duration, bool) {
        let beat = lock(&self.0);
        (beat.at.elapsed(), beat.is_opening)
    }
}

/// Something to do, of which somebody hears exactly once.
pub(crate) struct Piece {
    work: Box<dyn FnOnce() + Send>,
    give_up: GiveUp,
    pulse: Pulse,
    is_first: bool,
}

/// Says that nothing comes of it. Does nothing if something has been said already.
type GiveUp = Arc<dyn Fn() + Send + Sync>;

impl Piece {
    /// `tell` gets what came of the `work`, or nothing if it broke off, hangs, or never began.
    /// `late` gets what comes after that.
    pub fn new<T: 'static>(
        work: impl FnOnce(&Pulse) -> T + Send + 'static,
        tell: impl FnOnce(Option<T>) + Send + 'static,
        late: impl FnOnce(T) + Send + 'static,
    ) -> Self {
        let pulse = Pulse::new();
        let tell = Arc::new(Mutex::new(Some(tell)));
        let (own, told) = (pulse.clone(), tell.clone());
        let work = move || {
            let made = work(&own);
            let tell = lock(&told).take();
            match tell {
                Some(tell) => tell(Some(made)),
                None => late(made),
            }
        };
        let own = pulse.clone();
        let give_up = move || {
            own.ends();
            let tell = lock(&tell).take();
            if let Some(tell) = tell {
                tell(None);
            }
        };
        Self {
            work: Box::new(work),
            give_up: Arc::new(give_up),
            pulse,
            is_first: false,
        }
    }

    /// Does it in a thread of its own.
    pub fn run(self) {
        let Self { work, give_up, .. } = self;
        let started = thread::Builder::new().name("copy".into()).spawn(work);
        if started.is_err() {
            give_up();
        }
    }
}

/// One that has begun.
struct Doing {
    pulse: Pulse,
    give_up: GiveUp,
    /// It has no place any more, and its thread ends with it.
    is_beside: bool,
}

#[derive(Default)]
struct Queue {
    waits: VecDeque<Piece>,
    doing: BTreeMap<u64, Doing>,
    last: u64,
    /// The threads that go on with the next piece.
    places: usize,
    is_watched: bool,
}

struct Shared {
    queue: Mutex<Queue>,
    name: &'static str,
    most: usize,
    patience: Duration,
}

impl Shared {
    /// Until there is nothing more to do, or the place is gone.
    fn serve(&self) {
        loop {
            let mut own = lock(&self.queue);
            let Some(piece) = own.waits.pop_front() else {
                own.places -= 1;
                return;
            };
            let Piece {
                work,
                give_up,
                pulse,
                ..
            } = piece;
            own.last += 1;
            let number = own.last;
            pulse.begins();
            let doing = Doing {
                pulse,
                give_up: give_up.clone(),
                is_beside: false,
            };
            own.doing.insert(number, doing);
            drop(own);
            // If one breaks off, the others are still done.
            let _ = catch_unwind(AssertUnwindSafe(work));
            let done = lock(&self.queue).doing.remove(&number);
            give_up();
            if done.is_none_or(|done| done.is_beside) {
                return;
            }
        }
    }

    /// Begins with what waits, as far as there are places. Returns what nobody will ever do.
    fn fill(self: &Arc<Self>, own: &mut Queue) -> Vec<Piece> {
        for _ in 0..own.waits.len().min(self.most - own.places) {
            let shared = self.clone();
            let thread = thread::Builder::new().name(self.name.into());
            if thread.spawn(move || shared.serve()).is_ok() {
                own.places += 1;
            } else if own.places == 0 {
                return own.waits.drain(..).collect();
            } else {
                // One of those that are there comes to it.
                break;
            }
        }
        vec![]
    }

    /// Gives the places of those that hang to others. False once there is nothing to look after.
    fn look(self: &Arc<Self>) -> bool {
        let mut own = lock(&self.queue);
        let mut over: Vec<GiveUp> = vec![];
        let mut beside = own.doing.values().filter(|doing| doing.is_beside).count();
        let (mut free, mut stuck) = (0, 0);
        for doing in own.doing.values_mut() {
            let (still, is_opening) = doing.pulse.still();
            if still < self.patience {
                continue;
            }
            if !is_opening || still >= self.patience * OPENS {
                over.push(doing.give_up.clone());
            }
            if doing.is_beside {
                continue;
            }
            if beside < MOST_BESIDE {
                doing.is_beside = true;
                beside += 1;
                free += 1;
            } else {
                stuck += 1;
            }
        }
        own.places -= free;
        let mut refused = vec![];
        if stuck == self.most {
            // Nobody knows when this ends. Whoever hears of it can try again.
            refused.extend(own.waits.drain(..));
        }
        refused.extend(self.fill(&mut own));
        let goes_on = !(own.doing.is_empty() && own.waits.is_empty());
        own.is_watched = goes_on;
        drop(own);
        over.extend(refused.into_iter().map(|piece| piece.give_up));
        for give_up in over {
            give_up();
        }
        goes_on
    }
}

pub(crate) struct Crew(Arc<Shared>);

impl Crew {
    /// It does at most so many things at the same time. A place goes to another piece once nothing
    /// has moved in there for as long as `patience`.
    pub fn new(name: &'static str, most: usize, patience: Duration) -> Self {
        Self(Arc::new(Shared {
            queue: Mutex::default(),
            name,
            most,
            patience,
        }))
    }

    /// The same as [`Self::give`], but ahead of everything that came that way and still waits.
    pub fn give_first(&self, mut piece: Piece) {
        piece.is_first = true;
        self.give(piece);
    }

    /// Does this after everything that came before it has at least begun.
    pub fn give(&self, piece: Piece) {
        let mut own = lock(&self.0.queue);
        let ahead = own.waits.iter().take_while(|one| one.is_first).count();
        let at = if piece.is_first {
            ahead
        } else {
            own.waits.len()
        };
        own.waits.insert(at, piece);
        let refused = self.0.fill(&mut own);
        if !own.is_watched {
            let shared = self.0.clone();
            let watch = move || {
                loop {
                    thread::sleep(shared.patience / 8);
                    if !shared.look() {
                        return;
                    }
                }
            };
            // Without it, the next piece tries again.
            let thread = thread::Builder::new().name("watch".into());
            own.is_watched = thread.spawn(watch).is_ok();
        }
        drop(own);
        for piece in refused {
            (piece.give_up)();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        atomic::{AtomicUsize, Ordering::SeqCst},
        mpsc::{Receiver, Sender, channel},
    };

    use super::*;

    const SOON: Duration = Duration::from_secs(20);
    const NEVER: Duration = Duration::from_secs(3_600);

    /// Which one it was, and what it said.
    type Said = (usize, Option<&'static str>);

    fn piece(
        at: usize,
        said: &Sender<Said>,
        work: impl FnOnce(&Pulse) -> &'static str + Send + 'static,
    ) -> Piece {
        let (tells, late) = (said.clone(), said.clone());
        Piece::new(
            work,
            move |made| tells.send((at, made)).unwrap(),
            move |_| late.send((at, Some("late"))).unwrap(),
        )
    }

    fn next(said: &Receiver<Said>) -> Said {
        said.recv_timeout(SOON).expect("it says something")
    }

    #[test]
    fn a_few_that_somebody_waits_for_go_ahead_of_very_many() {
        let crew = Crew::new("test", 1, NEVER);
        let (says, said) = channel();
        let (goes_on, waits) = channel::<()>();
        let (begins, begun) = channel::<()>();
        crew.give(piece(0, &says, move |_| {
            begins.send(()).unwrap();
            let _ = waits.recv();
            "done"
        }));
        // Until then it waits like the others, and they would go ahead of it.
        begun.recv_timeout(SOON).unwrap();
        for at in [3, 4] {
            crew.give(piece(at, &says, |_| "done"));
        }
        for at in [1, 2] {
            crew.give_first(piece(at, &says, |_| "done"));
        }
        goes_on.send(()).unwrap();
        for at in 0..5 {
            assert_eq!(next(&said), (at, Some("done")));
        }
    }

    #[test]
    fn work_that_breaks_off_costs_no_thread() {
        let crew = Crew::new("test", 1, NEVER);
        let (says, said) = channel();
        crew.give(piece(0, &says, |_| {
            panic!("this one is meant to break off")
        }));
        crew.give(piece(1, &says, |_| "done"));
        assert_eq!([next(&said), next(&said)], [(0, None), (1, Some("done"))]);
    }

    #[test]
    fn whatever_hangs_is_said_and_never_takes_more_threads_than_there_may_be() {
        const MOST: usize = 2;
        const ALL: usize = 20;
        let crew = Crew::new("test", MOST, Duration::from_millis(500));
        let (says, said) = channel();
        let began = Arc::new(AtomicUsize::new(0));
        let (go_on, goes_on) = channel::<()>();
        let goes_on = Arc::new(Mutex::new(goes_on));
        for at in 0..ALL {
            let (began, goes_on) = (began.clone(), goes_on.clone());
            crew.give(piece(at, &says, move |pulse| {
                began.fetch_add(1, SeqCst);
                pulse.moves();
                // Until the test lets go of the other end.
                let _ = lock(&goes_on).recv();
                "too late"
            }));
        }
        let mut lost: Vec<usize> = vec![];
        for _ in 0..ALL {
            let (at, what) = next(&said);
            assert_eq!(what, None);
            lost.push(at);
        }
        lost.sort_unstable();
        assert_eq!(lost, (0..ALL).collect::<Vec<_>>());
        let began = began.load(SeqCst);
        assert_eq!(began, MOST + MOST_BESIDE);

        // The other apps have woken up. Nobody hears the same thing twice, and there is room again.
        drop(go_on);
        for _ in 0..began {
            assert_eq!(next(&said).1, Some("late"));
        }
        crew.give(piece(ALL, &says, |_| "done"));
        assert_eq!(next(&said), (ALL, Some("done")));
    }

    #[test]
    fn a_file_that_takes_long_to_open_holds_up_nobody_and_still_counts() {
        let crew = Crew::new("test", 1, Duration::from_secs(1));
        let (says, said) = channel();
        let (opens, opened) = channel::<()>();
        crew.give(piece(0, &says, move |_| {
            // Only the next one ends this.
            let _ = opened.recv();
            "opened"
        }));
        crew.give(piece(1, &says, move |_| {
            drop(opens);
            "done"
        }));
        let mut both = [next(&said), next(&said)];
        both.sort_unstable();
        assert_eq!(both, [(0, Some("opened")), (1, Some("done"))]);
    }
}
