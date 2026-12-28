//! A thread for the players that may let someone wait. It takes orders, and leaves how far it
//! is and the newest picture where the interface finds them.

use std::{
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    time::{Duration, Instant},
};

use crate::{Engine, Frame, Look, Order, Problem, State};

/// While something moves.
const OFTEN: Duration = Duration::from_millis(8);
const SELDOM: Duration = Duration::from_millis(500);
/// After an order there can be a new picture, even in a film that stands still.
const AFTER_AN_ORDER: Duration = Duration::from_secs(2);

#[derive(Default)]
struct Shown {
    look: Look,
    frame: Option<Frame>,
}

/// It ends once this is gone.
pub struct Behind {
    orders: Sender<Order>,
    shown: Arc<Mutex<Shown>>,
}

fn lock(shown: &Mutex<Shown>) -> MutexGuard<'_, Shown> {
    shown.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Behind {
    /// `open` runs in the new thread, and what it makes stays there.
    pub fn start<E: Engine>(
        open: impl FnOnce() -> Result<E, Problem> + Send + 'static,
    ) -> Result<Self, Problem> {
        let (orders, ordered) = channel();
        let shown = Arc::new(Mutex::new(Shown::default()));
        let own = shown.clone();
        let thread = std::thread::Builder::new().name("player".into());
        let started = thread.spawn(move || match open() {
            Ok(engine) => run(engine, &ordered, &own),
            Err(problem) => lock(&own).look.problem = Some(problem),
        });
        started.map_err(|_| Problem::Nothing)?;
        Ok(Self { orders, shown })
    }
}

impl Engine for Behind {
    fn order(&mut self, order: Order) {
        // It fails once the player has given up, and then it has said why.
        let _ = self.orders.send(order);
    }

    fn look(&mut self) -> Look {
        lock(&self.shown).look.clone()
    }

    fn frame(&mut self) -> Option<Frame> {
        lock(&self.shown).frame.take()
    }
}

/// Leaves out what a later order makes useless. Someone who pulls at the position asks for
/// more places than any player can go to.
fn shorten(orders: Vec<Order>) -> Vec<Order> {
    let mut kept: Vec<Order> = vec![];
    for order in orders {
        if let (Some(Order::Seek(last)), Order::Seek(to)) = (kept.last_mut(), order) {
            *last = to;
        } else {
            kept.push(order);
        }
    }
    kept
}

fn run(mut engine: impl Engine, orders: &Receiver<Order>, shown: &Mutex<Shown>) {
    let mut last_order = Instant::now();
    let mut state = State::Opening;
    loop {
        let moves = matches!(state, State::Opening | State::Playing);
        let wait = if moves || last_order.elapsed() < AFTER_AN_ORDER {
            OFTEN
        } else {
            SELDOM
        };
        match orders.recv_timeout(wait) {
            Ok(first) => {
                let all = std::iter::once(first).chain(orders.try_iter()).collect();
                shorten(all)
                    .into_iter()
                    .for_each(|order| engine.order(order));
                last_order = Instant::now();
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let look = engine.look();
        let frame = engine.frame();
        let has_ended = look.problem.is_some();
        state = look.state;
        let mut shown = lock(shown);
        shown.look = look;
        if frame.is_some() {
            shown.frame = frame;
        }
        if has_ended {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Counts, and says what it was told.
    struct Counts {
        at: f64,
        told: Arc<Mutex<Vec<Order>>>,
    }

    impl Engine for Counts {
        fn order(&mut self, order: Order) {
            self.told.lock().unwrap().push(order);
            if let Order::Seek(to) = order {
                self.at = to;
            }
        }
        fn look(&mut self) -> Look {
            Look {
                state: State::Playing,
                at: self.at,
                problem: (self.at > 10.).then_some(Problem::Broken),
                ..Look::default()
            }
        }
        fn frame(&mut self) -> Option<Frame> {
            None
        }
    }

    fn until(behind: &mut Behind, what: impl Fn(&Look) -> bool) -> Look {
        let begins = Instant::now();
        loop {
            let look = behind.look();
            if what(&look) {
                return look;
            }
            assert!(begins.elapsed() < Duration::from_secs(20), "{look:?}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn orders_reach_the_player_and_its_state_comes_back() {
        let told = Arc::new(Mutex::new(vec![]));
        let own = told.clone();
        let mut behind = Behind::start(move || Ok(Counts { at: 0., told: own })).unwrap();
        behind.order(Order::Play);
        behind.order(Order::Seek(4.));
        assert_eq!(until(&mut behind, |look| look.at == 4.).problem, None);
        assert_eq!(*told.lock().unwrap(), [Order::Play, Order::Seek(4.)]);
        behind.order(Order::Seek(11.));
        let look = until(&mut behind, |look| look.problem.is_some());
        assert_eq!(look.problem, Some(Problem::Broken));
        // Nobody is there any more, and that does no harm.
        behind.order(Order::Pause);
    }

    #[test]
    fn a_player_that_cannot_start_says_so() {
        let mut behind = Behind::start(|| Err::<Counts, _>(Problem::Nothing)).unwrap();
        let look = until(&mut behind, |look| look.problem.is_some());
        assert_eq!(look.problem, Some(Problem::Nothing));
    }

    #[test]
    fn only_the_last_of_many_places_counts() {
        use Order::{Pause, Play, Seek};
        let orders = vec![Pause, Seek(1.), Seek(2.), Seek(3.), Play, Seek(4.)];
        assert_eq!(shorten(orders), [Pause, Seek(3.), Play, Seek(4.)]);
    }
}
