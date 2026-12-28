//! A player that does what a test says, in the thread of that test.

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
};

use crate::{Engine, Frame, Kind, Look, Order, State};

thread_local! {
    static ALL: RefCell<Option<Vec<Played>>> = const { RefCell::new(None) };
}

struct Inner {
    path: PathBuf,
    kind: Kind,
    orders: Vec<Order>,
    look: Look,
    frame: Option<Frame>,
    open: bool,
}

/// One file that the app has opened, as the test sees it.
#[derive(Clone)]
pub struct Played(Rc<RefCell<Inner>>);

/// From now on nothing in this thread reaches the player of the system. Returns what has been
/// opened since the first call, the newest last.
pub fn played() -> Vec<Played> {
    ALL.with_borrow_mut(|all| all.get_or_insert_default().clone())
}

impl Played {
    pub fn path(&self) -> PathBuf {
        self.0.borrow().path.clone()
    }

    pub fn kind(&self) -> Kind {
        self.0.borrow().kind.clone()
    }

    /// What it was told since the last call.
    pub fn orders(&self) -> Vec<Order> {
        std::mem::take(&mut self.0.borrow_mut().orders)
    }

    /// What it says from now on, until the next order.
    pub fn says(&self, look: Look) {
        self.0.borrow_mut().look = look;
    }

    pub fn shows(&self, frame: Frame) {
        self.0.borrow_mut().frame = Some(frame);
    }

    /// Whether the app still has it.
    pub fn is_open(&self) -> bool {
        self.0.borrow().open
    }
}

pub struct Fake(Played);

/// Nothing if the test hasn't asked for it with [`played`].
pub fn open(path: &Path, kind: &Kind) -> Option<Fake> {
    let one = Played(Rc::new(RefCell::new(Inner {
        path: path.to_owned(),
        kind: kind.clone(),
        orders: vec![],
        look: Look {
            state: State::Paused,
            length: Some(60.),
            ..Look::default()
        },
        frame: None,
        open: true,
    })));
    ALL.with_borrow_mut(|all| {
        all.as_mut()?.push(one.clone());
        Some(Fake(one))
    })
}

impl Engine for Fake {
    fn order(&mut self, order: Order) {
        let mut inner = self.0.0.borrow_mut();
        inner.orders.push(order);
        match order {
            Order::Play => inner.look.state = State::Playing,
            Order::Pause => inner.look.state = State::Paused,
            Order::Seek(to) => inner.look.at = to,
            Order::Volume(_) | Order::Speed(_) => {}
        }
    }

    fn look(&mut self) -> Look {
        self.0.0.borrow().look.clone()
    }

    fn frame(&mut self) -> Option<Frame> {
        self.0.0.borrow_mut().frame.take()
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.0.0.borrow_mut().open = false;
    }
}
