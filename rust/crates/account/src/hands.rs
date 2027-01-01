//! The network's [`thread`](crate::thread) for a computer, with another one for the key store.
//! That one can wait for a person, and no connection should end because of it.

use std::{
    io,
    sync::{Arc, mpsc},
    thread::Builder,
};

use aulora_api::Id;
use aulora_storage::SecretVault;
use rustls::crypto::CryptoProvider;

use crate::{
    Do, Event, Left, Notes, Saved, Unopened, left,
    net::Trust,
    thread::{self, Net},
    vault::Vault,
};

/// Another thread has something for the app.
pub(crate) enum Source {
    /// See [`Hands::events`].
    Network,
    KeyStore(Event),
}

pub(crate) enum Hands {
    Threads {
        network: Net,
        keys: mpsc::Sender<Order>,
        /// The key store can be busy for a while, and the app can end before that. So who has left is
        /// written down ahead of it.
        notes: Notes,
        left: Option<Left>,
    },
    /// Nothing is carried out. A test takes the orders and says what came of them.
    #[cfg(any(test, feature = "fixtures"))]
    Played(std::cell::RefCell<Vec<Do>>),
}

/// For the thread of the key store.
pub(crate) enum Order {
    Do(Do),
    /// Drops it.
    Done(Box<dyn Send>),
}

/// The network's thread has nothing to do with the sign-ins here.
struct Elsewhere;

impl thread::Vault for Elsewhere {
    fn read(&mut self) -> Result<Saved, Unopened> {
        Err(Unopened::Busy)
    }
    fn write(&mut self, _: &Saved) -> bool {
        false
    }
    fn has(&self, _: &Id) -> bool {
        false
    }
}

impl Hands {
    pub fn start<V: SecretVault + 'static, T: Trust + 'static>(
        version: &'static str,
        agent: String,
        trust: fn(&CryptoProvider) -> T,
        vault: Vault<V>,
        notes: Notes,
        tell: Arc<dyn Fn(Source) + Send + Sync>,
    ) -> io::Result<Self> {
        let wake = tell.clone();
        let wake = move || {
            wake(Source::Network);
            true
        };
        let left = thread::Vault::left(&vault).cloned();
        let network = Net::start(version, agent, || Elsewhere, trust, wake)?;
        let (keys, orders) = mpsc::channel();
        Builder::new()
            .name("sign-ins".into())
            .spawn(move || serve(vault, orders, &*tell))?;
        Ok(Self::Threads {
            network,
            keys,
            notes,
            left,
        })
    }

    /// Drops `guard` once the key store has done everything that was asked of it until now.
    pub fn finish(&self, guard: impl Send + 'static) {
        match self {
            Self::Threads { keys, notes, .. } => {
                let keys = keys.clone();
                notes.run(move || drop(keys.send(Order::Done(Box::new(guard)))));
            }
            #[cfg(any(test, feature = "fixtures"))]
            Self::Played(_) => drop(guard),
        }
    }

    /// Leaves out [`Do::Browse`], which is the app's.
    pub fn carry_out(&self, order: Do) {
        match (self, order) {
            // The thread lives as long as this does.
            (
                Self::Threads {
                    keys, notes, left, ..
                },
                order @ (Do::Recall | Do::Keep { .. }),
            ) => {
                let (keys, left) = (keys.clone(), left.clone());
                notes.run(move || {
                    if let Some(left) = left {
                        left.note_order(&order);
                    }
                    drop(keys.send(Order::Do(order)));
                });
            }
            (Self::Threads { network, .. }, order) => network.order(order),
            #[cfg(any(test, feature = "fixtures"))]
            (Self::Played(orders), order) => orders.borrow_mut().push(order),
        }
    }

    /// See [`Net::hold`].
    pub fn hold(&self, socket: u64) {
        match self {
            Self::Threads { network, .. } => network.hold(socket),
            #[cfg(any(test, feature = "fixtures"))]
            Self::Played(_) => {}
        }
    }

    /// See [`Net::release`].
    pub fn release(&self, socket: u64) {
        match self {
            Self::Threads { network, .. } => network.release(socket),
            #[cfg(any(test, feature = "fixtures"))]
            Self::Played(_) => {}
        }
    }

    /// What a test's key store says to this, if somebody leaves with it: nothing is there any more.
    #[cfg(any(test, feature = "fixtures"))]
    pub fn plays(&self, order: &Do) -> Option<Event> {
        match (self, order) {
            (Self::Played(_), Do::Keep { ticket, gone, .. }) if !gone.is_empty() => {
                Some(Event::Saved {
                    ticket: *ticket,
                    kept: true,
                    gone: crate::Departed::Gone,
                })
            }
            _ => None,
        }
    }

    /// What the network brought since the last call, but not more than `most`. Whether others
    /// may wait: then ask again.
    pub fn events(&self, most: usize) -> (Vec<Event>, bool) {
        match self {
            Self::Threads { network, .. } => network.some_events(most),
            #[cfg(any(test, feature = "fixtures"))]
            Self::Played(_) => (vec![], false),
        }
    }
}

fn serve<V: SecretVault>(
    mut vault: Vault<V>,
    orders: mpsc::Receiver<Order>,
    tell: &dyn Fn(Source),
) {
    for order in orders {
        match order {
            Order::Do(Do::Recall) => {
                tell(Source::KeyStore(Event::Recalled(left::recall(&mut vault))));
            }
            Order::Do(Do::Keep {
                ticket,
                saved,
                gone,
            }) => {
                let (kept, gone) = left::keep(&mut vault, &saved, &gone);
                tell(Source::KeyStore(Event::Saved { ticket, kept, gone }));
            }
            Order::Do(_) => {}
            Order::Done(guard) => drop(guard),
        }
    }
}
